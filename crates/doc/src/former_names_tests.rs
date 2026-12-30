use super::*;
use serde_json::json;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec2;

fn kind(v: Value) -> crate::FeatureKind {
    serde_json::from_value(v).unwrap()
}

fn ball() -> Value {
    json!({"type": "sphere", "center": [0.0, 0.0, 0.0], "radius": "50", "operation": "new_body"})
}

/// A cut that leaves the ball's seam in two pieces, south and north.
fn side_cut() -> Value {
    json!({"type": "box", "corner": [20.0, -100.0, -100.0], "length": "50", "width": "200", "height": "200", "operation": "cut"})
}

const NORTH: [f64; 3] = [10.0, 0.0, 48.989_794_855_663_56];
const SOUTH: [f64; 3] = [10.0, 0.0, -48.989_794_855_663_56];
const NOWHERE: [f64; 3] = [-50.0, 0.0, 0.0];

fn design(features: Vec<Value>) -> Document {
    let mut doc = Document::new("poles");
    for f in features {
        doc.add_feature(kind(f), None).unwrap();
    }
    doc
}

/// A round of the edge `name` picked at `at`, the last feature of `doc`.
fn round(doc: &mut Document, name: &str, at: [f64; 3]) {
    doc.add_feature(kind(json!({"type": "fillet", "edges": [at], "radius": "1"})), None).unwrap();
    doc.features.last_mut().unwrap().edge_names = vec![name.into()];
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    /// A build on scx while poles were edges.
    Poles,
    /// A build on scx before exact numbers.
    EarlyScx,
    Solidcore,
    /// A release on solidcore, which knows neither change.
    Release,
    ThisBuild,
}

/// `doc` as `by` saved it.
fn saved(doc: &Document, by: By) -> Value {
    let mut file: Value = serde_json::from_str(&doc.to_json()).unwrap();
    let lacks: &[&str] = match by {
        By::Poles | By::Solidcore => &["pole-edge-numbers"],
        By::EarlyScx | By::Release => &["pole-edge-numbers", "exact-piece-numbers"],
        By::ThisBuild => &[],
    };
    let pending: Vec<String> = crate::format::pending_names().into_iter().filter(|n| !lacks.contains(&n.as_str())).collect();
    file["format_pending"] = json!(pending);
    file.as_object_mut().unwrap().remove("kernel");
    if !matches!(by, By::Solidcore | By::Release) {
        file["kernel"] = json!({"route": {"*": "scx"}});
    }
    file
}

fn open(file: &Value) -> Document {
    Document::from_json(&file.to_string()).unwrap()
}

fn last_name(doc: &Document) -> String {
    doc.features.last().unwrap().edge_names[0].clone()
}

/// The height of the middle of the edge `name` finds on `body` for a pick at `at`.
fn height(doc: &Document, name: &str, at: Vec3) -> f64 {
    let mut model = Model::new();
    model.evaluate(doc);
    let body = model.state().bodies[0].clone();
    let hit = crate::name_lookup::locate_edge(&body, name, at).unwrap();
    solidcraft_kernel::edge_middle(&body.body, hit.edge).unwrap().unwrap().z
}

/// Builds on scx that counted a pole as an edge (decision 57) numbered a ball's seam after its
/// south pole, so `F1:side~2` on a side-cut ball was the southern piece there and the northern
/// one on solidcore, as it is today. A design opened there keeps names of both. The pick saved
/// with a reference tells them apart; without one that does, the reference must be picked again.
#[test]
fn edge_names_saved_while_poles_were_edges_follow_their_edges() {
    let whole = || vec![ball()];
    let cut = || vec![ball(), side_cut()];
    let cases: Vec<(&str, Vec<Value>, &str, [f64; 3], &str)> = vec![
        ("the seam", whole(), "F1:side~2", NORTH, "F1:side"),
        ("a pole", whole(), "F1:side~1", NORTH, "??F1:side~1"),
        ("only then", cut(), "F1:side~3", NOWHERE, "F1:side~2"),
        ("only today", cut(), "F1:side~1", SOUTH, "F1:side~1"),
        ("picked south", cut(), "F1:side~2", SOUTH, "F1:side~1"),
        ("picked north on solidcore", cut(), "F1:side~2", NORTH, "F1:side~2"),
        ("no telling", cut(), "F1:side~2", NOWHERE, "??F1:side~2"),
        ("a pole's number no edge has", cut(), "F1:side~4", NORTH, "??F1:side~4"),
        // South's number today was the south pole's: a point on neither, or at the pole, where
        // the seam's southern piece ends too, tells nothing.
        ("a pole's or an edge's", cut(), "F1:side~1", NOWHERE, "??F1:side~1"),
        ("picked at the pole", cut(), "F1:side~1", [0.0, 0.0, -50.0], "??F1:side~1"),
        ("no pole's group", cut(), "F1:side|F2:-x~2", NOWHERE, "F1:side|F2:-x~2"),
    ];
    for (what, features, name, at, want) in cases {
        let mut doc = design(features);
        round(&mut doc, name, at);
        let opened = open(&saved(&doc, By::Poles));
        assert_eq!(last_name(&opened), want, "{what}");
        let label = &opened.features.last().unwrap().name;
        assert_eq!(opened.load_warnings.iter().any(|w| w.starts_with(label.as_str()) && w.contains(name)), want.starts_with('?'), "{what}");
        for by in [By::Solidcore, By::ThisBuild] {
            assert_eq!(last_name(&open(&saved(&doc, by))), name, "{what}: left alone");
        }
        // Saved again by this build, it opens as it is.
        let again = open(&serde_json::from_str(&opened.to_json()).unwrap());
        assert_eq!(last_name(&again), want, "{what}: again");
    }
}

/// A design saved on scx before edges were numbered by exact points lacks both changes: its
/// names are read once, by the numbers with poles and without, and not a second time.
#[test]
fn an_early_scx_design_is_read_once_for_both_numberings() {
    for (at, want) in [(SOUTH, "F1:side~1"), (NORTH, "F1:side~2"), (NOWHERE, "??F1:side~2")] {
        let mut doc = design(vec![ball(), side_cut()]);
        round(&mut doc, "F1:side~2", at);
        assert_eq!(last_name(&open(&saved(&doc, By::EarlyScx))), want, "{at:?}");
    }
}

/// `file`, a saved design, with 18 sketches of 5,000 lines after its features, as text: more than a
/// design may take as JSON values.
fn with_large_sketches(file: &Value) -> String {
    let (mut points, mut curves) = (vec![r#"{"id":"origin","pos":[0.0,0.0],"fixed":true}"#.to_string()], Vec::new());
    for i in 1..=5_000 {
        let (x, y) = (f64::from(i % 100) * 2.0, f64::from(i / 100) * 2.0);
        let (a, b) = (2 * i - 1, 2 * i);
        points.push(format!(r#"{{"id":"p{a}","pos":[{x:?},{y:?}],"fixed":false}}"#));
        points.push(format!(r#"{{"id":"p{b}","pos":[{:?},{:?}],"fixed":false}}"#, x + 1.234567, y + 0.5));
        curves.push(format!(r#"{{"id":"l{i}","type":"line","a":{a},"b":{b},"construction":false}}"#));
    }
    let sketch = format!(r#"{{"points":[{}],"curves":[{}],"constraints":[]}}"#, points.join(","), curves.join(","));
    let mut features: Vec<String> = file["features"].as_array().unwrap().iter().map(ToString::to_string).collect();
    features.extend((100..118).map(|id| {
        format!(r#"{{"id":{id},"name":"Large{id}","suppressed":false,"type":"sketch","plane":{{"type":"origin","name":"XY"}},"sketch":{sketch}}}"#)
    }));
    let mut design = file.clone();
    design["next_id"] = json!(200);
    design["features"] = json!("HERE");
    design.to_string().replace(r#""HERE""#, &format!("[{}]", features.join(",")))
}

/// A design too large to hold as JSON values opens, its former numbers followed as in a small one:
/// one saved while poles were edges (`pole-edge-numbers`) and one from before exact numbers
/// (`exact-piece-numbers`).
#[test]
fn a_large_design_has_its_former_numbers_followed() {
    for (by, name, at, want) in [(By::Poles, "F1:side~3", NORTH, "F1:side~2"), (By::EarlyScx, "F1:side~2", SOUTH, "F1:side~1")] {
        let mut doc = design(vec![ball(), side_cut()]);
        round(&mut doc, name, at);
        let large = with_large_sketches(&saved(&doc, by));
        assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
        let opened = Document::from_json(&large).unwrap();
        assert_eq!((opened.features.len(), opened.features[2].edge_names[0].as_str()), (21, want));
    }
}

/// So has it its picks of profiles by place, saved by a test build on scx that listed the lobes of
/// two crossed ellipses in the order of their loops (`tied-profiles-largest-first`, behaviour
/// decision 258): there the lobe at -x was the second, here it is the first.
#[test]
fn a_large_design_has_its_picks_by_place_followed() {
    let mut sk = solidcraft_sketch::Sketch::new();
    for m in [Vec2::new(0.0, 40.0), Vec2::new(40.0, 0.0)] {
        let c = sk.add_point(Vec2::ZERO, None).unwrap();
        let m = sk.add_point(m, None).unwrap();
        sk.add_curve(solidcraft_sketch::CurveKind::Ellipse { c, m, r: 20.0 }, None).unwrap();
    }
    let mut doc = Document::new("Lobe");
    let sketch = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let extrude = json!({"type": "extrude", "sketch": sketch, "profiles": {"type": "indices", "indices": [2]},
        "extent": {"convention": "total_distance", "direction": "positive", "distance": "5"}, "operation": "new_body"});
    doc.add_feature(kind(extrude), None).unwrap();
    let mut file = saved(&doc, By::ThisBuild);
    file["format_pending"].as_array_mut().unwrap().retain(|n| n != "tied-profiles-largest-first");
    // A step that builds the design to look for its names builds that lobe already.
    let version = crate::format::version_of(file["format"].as_str().unwrap()).unwrap();
    let applied: Vec<String> = serde_json::from_value(file["format_pending"].clone()).unwrap();
    let looked_at = crate::format::typed_for_upgrade(&file.to_string(), version, Some(applied.as_slice())).unwrap();
    assert!(
        matches!(&looked_at.features[1].kind, crate::FeatureKind::Extrude { profiles: crate::ProfileSel::Indices { indices }, .. } if indices == &[1])
    );
    let large = with_large_sketches(&file);
    assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
    let opened = Document::from_json(&large).unwrap();
    let crate::FeatureKind::Extrude { profiles, .. } = &opened.features[1].kind else { panic!("{:?}", opened.features[1].kind) };
    assert_eq!(*profiles, crate::ProfileSel::Indices { indices: vec![1] });
}

/// So does it get the order of its tied pieces from the model saved with it (`tied-piece-order`,
/// behaviour decision 236).
#[test]
fn a_large_design_gets_the_order_of_its_tied_pieces() {
    let mut file = saved(&design(vec![ball(), side_cut()]), By::Solidcore);
    file["format_pending"].as_array_mut().unwrap().retain(|n| n != "tied-piece-order");
    let large = with_large_sketches(&file);
    assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
    let model = json!({
        "features": [{"id": 1, "state": 0, "skipped": false}, {"id": 2, "state": 1, "skipped": false}],
        "states": [{"bodies": []}, {"bodies": [[0, 2]]}],
        "model_bodies": [{"name": "Body1", "names": 0, "key": "k0"}, {"name": "Body2", "names": 1, "key": "k1"}],
        "names": [{"faces": ["F2:side:l1", "F2:side:l4"]}, {"faces": ["F2:side:l1", "F2:side:l3"]}]
    });
    let model = std::sync::Arc::new(crate::saved_pieces::SavedPieces::read(model).expect("a model is read"));
    let parts = crate::render_resources::ContainerParts { model_names: Some(model), ..Default::default() };
    let (opened, _) = crate::render_resources::with_container_parts(parts, || Document::from_json(&large).unwrap());
    let order = opened.features[1].tied_pieces.as_ref().expect("the step gives the order");
    let faces: Vec<&[String]> = order.iter().map(|piece| piece.faces.as_slice()).collect();
    assert_eq!(faces, [["F2:side:l1", "F2:side:l4"], ["F2:side:l1", "F2:side:l3"]]);
}

/// So has it its chamfers marked by who saved it (`chamfer-one-plane`, behaviour decision 168): one saved on
/// scx keeps the one plane two of them left of a flat, one saved on solidcore the ridge.
#[test]
fn a_large_design_has_its_chamfers_marked_by_who_saved_it() {
    for (by, want) in [(By::EarlyScx, true), (By::Release, false)] {
        let mut doc = design(vec![ball(), side_cut()]);
        doc.add_feature(kind(json!({"type": "chamfer", "edges": [NORTH], "distance": "1"})), None).unwrap();
        let mut file = saved(&doc, by);
        file["format_pending"].as_array_mut().unwrap().retain(|n| n != "chamfer-one-plane");
        for feature in file["features"].as_array_mut().unwrap() {
            feature.as_object_mut().unwrap().remove("one_plane");
        }
        let large = with_large_sketches(&file);
        assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
        let opened = Document::from_json(&large).unwrap();
        assert!(
            matches!(opened.features[2].kind, crate::FeatureKind::Chamfer { one_plane, .. } if one_plane == want),
            "{:?}",
            opened.features[2].kind
        );
    }
}

/// So has it its drafts (`draft-from-pull`, behaviour decision 262): one saved on scx measures its angle from the
/// pull, one saved on solidcore adds it to the face's lean.
#[test]
fn a_large_design_has_its_drafts_marked_by_who_saved_it() {
    for (by, want) in [(By::EarlyScx, true), (By::Release, false)] {
        let mut doc = design(vec![ball(), side_cut()]);
        doc.add_feature(
            kind(json!({"type": "draft", "faces": [[20, 0, 0]], "angle": "3", "neutral": {"type": "origin", "name": "XY"}, "pull": [0, 0, 1]})),
            None,
        )
        .unwrap();
        let mut file = saved(&doc, by);
        file["format_pending"].as_array_mut().unwrap().retain(|n| n != "draft-from-pull");
        let large = with_large_sketches(&file);
        assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
        let opened = Document::from_json(&large).unwrap();
        assert!(matches!(opened.features[2].kind, crate::FeatureKind::Draft { from_pull, .. } if from_pull == want), "{:?}", opened.features[2].kind);
    }
}

/// A rib with a draft and a pull across its sides has another shape since behaviour decision 262 where a build on scx
/// saved it before: opening it says so by name, whether the file has its saved bodies or not. Nothing is said of one
/// whose sides stand along the pull, of one without a pull, a draft or an angle, of one saved on solidcore, or once
/// the design is saved by this build.
#[test]
fn a_rib_drafted_from_a_pull_across_its_sides_is_told_of() {
    let rib = |more: Value| {
        let mut rib = json!({"type": "rib", "sketch": 1, "curves": ["l1"], "thickness": "2", "draft": "3 deg", "pull": [0, 1, 5]});
        rib.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        rib
    };
    let growth = json!({"type": "vector", "dir": [0, 0, 1]});
    for (more, plane, told) in [
        // Along the normal the sides stand along Z; in the plane of the sketch they lie along XY.
        (json!({"normal": true}), "XY", true),
        (json!({"normal": true, "web": true}), "XY", true),
        (json!({"normal": true, "pull": [0, 0, -2]}), "XY", false),
        // Just inside a millionth of a radian and just outside it, from the normal, the plane and the growth.
        (json!({"normal": true, "pull": [0, 9e-7, 1]}), "XY", false),
        (json!({"normal": true, "pull": [0, 1.1e-6, 1]}), "XY", true),
        (json!({"pull": [0, 1, 9e-7]}), "XY", false),
        (json!({"pull": [0, 1, 1.1e-6]}), "XY", true),
        (json!({"growth": growth, "pull": [0, 1.8e-6, 2]}), "XY", false),
        (json!({"growth": growth, "pull": [0, 2.2e-6, 2]}), "XY", true),
        (json!({}), "XY", true),
        (json!({"pull": [1, 2, 0]}), "XY", false),
        (json!({}), "YZ", false),
        (json!({"growth": growth}), "XY", true),
        (json!({"growth": growth, "pull": [0, 0, 3]}), "XY", false),
        (json!({"normal": true, "pull": null}), "XY", false),
        (json!({"normal": true, "draft": null}), "XY", false),
        (json!({"normal": true, "draft": "0 deg"}), "XY", false),
    ] {
        let sketch = json!({"type": "sketch", "plane": {"type": "origin", "name": plane}, "sketch": solidcraft_sketch::Sketch::default()});
        let doc = design(vec![sketch, rib(more.clone())]);
        let name = doc.features[1].name.clone();
        for (by, told) in [(By::EarlyScx, told), (By::Release, false), (By::ThisBuild, false)] {
            let this = matches!(by, By::ThisBuild);
            let mut file = saved(&doc, by);
            if !this {
                file["format_pending"].as_array_mut().unwrap().retain(|n| n != "draft-from-pull");
            }
            let opened = open(&file);
            let said: Vec<&String> = opened.load_warnings.iter().filter(|w| w.contains("test build")).collect();
            assert_eq!(said.len(), usize::from(told), "{plane} {more}: {said:?}");
            assert!(said.iter().all(|w| w.starts_with(&format!("{name}: its draft adds"))), "{said:?}");
        }
    }
}

/// So has it its net edits on a sheet loft told by the steps before them (`edit-and-rebuild-loft-net`,
/// behaviour decision 210): the first was made on the loft's own net, the second on the one the first left.
#[test]
fn a_large_design_has_its_net_edits_on_a_loft_told() {
    let rebuild = json!({"type": "surface_rebuild", "body": "Skin", "faces": [[0, 0, 0]], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 2},
        "tolerance": "0.01"});
    let loft = json!({"type": "surface_loft", "sections": [{"sketch": 100, "curves": ["l1"]}, {"sketch": 101, "curves": ["l1"]}]});
    let mut doc = design(vec![loft, rebuild.clone(), rebuild]);
    doc.features[0].body_names = vec!["Skin".into()];
    for step in &mut doc.features[1..] {
        step.face_names = vec!["F1:face:0".into()];
    }
    let mut file = saved(&doc, By::Solidcore);
    file["format_pending"].as_array_mut().unwrap().retain(|n| n != "edit-and-rebuild-loft-net");
    let large = with_large_sketches(&file);
    assert!(crate::json_budget::from_str_bounded(&large, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "too large to hold");
    let opened = Document::from_json(&large).unwrap();
    let told: Vec<_> = opened
        .features
        .iter()
        .filter_map(|f| if let crate::FeatureKind::SurfaceRebuild { loft_net, .. } = f.kind { Some(loft_net) } else { None })
        .collect();
    assert_eq!(told, [Some(crate::SavedLoftNet::AsLofted), Some(crate::SavedLoftNet::Edited)]);
}

/// A reference stands in the model just before its feature, whatever the history marker, and one
/// saved before an earlier feature was suppressed in the model with that feature.
#[test]
fn names_follow_past_the_marker_and_suppressed_features() {
    let mut doc = design(vec![ball(), side_cut()]);
    round(&mut doc, "F1:side~3", NORTH);
    for marker in [1, 2] {
        doc.marker = Some(marker);
        let opened = open(&saved(&doc, By::Poles));
        assert_eq!((last_name(&opened).as_str(), opened.marker), ("F1:side~2", Some(marker)));
    }
    doc.marker = None;
    doc.features[1].suppressed = true;
    let opened = open(&saved(&doc, By::Poles));
    assert_eq!(last_name(&opened), "F1:side~2");
    assert!(opened.features[1].suppressed);
    // The round itself suppressed.
    doc.features[1].suppressed = false;
    doc.features[2].suppressed = true;
    assert_eq!(last_name(&open(&saved(&doc, By::Poles))), "F1:side~2");
}

/// A drawing of `doc`'s one body, labelled like an edge, with a dimension of each edge named.
fn measured(doc: &Document, edges: &[&str]) -> crate::drawing::Drawing {
    use crate::drawing::view::{View, ViewKind, ViewPlace};
    use crate::drawing::{
        self, Drawing,
        dimension::{Dimension, DimensionKind, TextPlace},
    };
    use crate::drawing_view::{ViewDirection, ViewOverrides};
    use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
    let body = {
        let mut model = Model::new();
        model.evaluate(doc);
        model.state().bodies[0].clone()
    };
    let mut ids = crate::ids::IdSource::seeded(4896);
    let a3 = Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("F1:side~2", "en", "Sheet 1", a3, None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(drawing::Source { id: source, path: None });
    let (view, sheet) = (d.allocate_id(&mut ids).unwrap(), d.sheets[0].id);
    d.add_views([Arc::new(View {
        id: view,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(solidcraft_geom::drawing_view::NamedView::Front) },
        place: ViewPlace::At([150.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    for name in edges {
        let edge = crate::model_ref::ModelEdge { body: body.name.clone(), origin_feature: body.feature, name: (*name).into(), path: Vec::new() };
        let id = d.allocate_id(&mut ids).unwrap();
        d.add_dimensions([Arc::new(Dimension {
            id,
            view,
            kind: DimensionKind::Radial { edge, diameter: false },
            offset_mm: -10.0,
            text: TextPlace::Centred,
            decimals: 2,
            override_text: None,
            tolerance: None,
            role: Default::default(),
            last_good: None,
            from_model: None,
            text_height: None,
            length_format: None,
            first_end: None,
            second_end: None,
            extension_from_point: false,
            alternate_unit: None,
        })]);
    }
    d
}

/// Joints and drawing dimensions move in the same step as the features, each to the piece it was
/// on, and stay there saved and opened again; a feature, a joint or a design labelled like an
/// edge keeps its label.
#[test]
fn joints_and_dimensions_follow_their_edges_and_labels_stay() {
    use crate::drawing::dimension::DimensionKind;
    let mut doc = design(vec![ball(), side_cut()]);
    doc.features[1].name = "F1:side~2".into();
    doc.drawings.push(Arc::new(measured(&doc, &["F1:side~3", "F1:side~2"])));
    let mut design = saved(&doc, By::Poles);
    let origin = |name: &str, pick: [f64; 3]| json!({"occurrence": 0, "snap": {"type": "edge", "pick": pick, "edge": name}});
    design["assembly"] =
        json!({"joints": [{"id": 900, "name": "F1:side~2", "kind": "rigid", "a": origin("F1:side~2", SOUTH), "b": origin("F1:side~3", NORTH)}]});
    let opened = open(&design);
    let again = open(&serde_json::from_str(&opened.to_json()).unwrap());
    for doc in [&opened, &again] {
        let v: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let joint = &v["assembly"]["joints"][0];
        assert_eq!(
            (&joint["name"], &v["features"][1]["name"], &v["drawings"][0]["name"]),
            (&json!("F1:side~2"), &json!("F1:side~2"), &json!("F1:side~2"))
        );
        for (side, pick, north) in [("a", SOUTH, false), ("b", NORTH, true)] {
            let name = joint[side]["snap"]["edge"].as_str().unwrap();
            assert_eq!(height(doc, name, Vec3::new(pick[0], pick[1], pick[2])) > 0.0, north, "{side}: {name}");
        }
        // Nothing but its name says which piece a dimension measures: the one name both builds
        // gave is marked, the other is the northern piece.
        let names: Vec<&str> = doc.drawings[0]
            .dimensions
            .iter()
            .map(|d| match &d.kind {
                DimensionKind::Radial { edge, .. } => edge.name.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(names, ["F1:side~2", "??F1:side~2"]);
        assert!(height(doc, names[0], Vec3::new(NOWHERE[0], NOWHERE[1], NOWHERE[2])) > 0.0);
    }
    assert_eq!(opened.load_warnings.iter().filter(|w| w.contains("pick it again")).count(), 1, "{:?}", opened.load_warnings);
}

/// The names of the edges the dimensions of `doc`'s one drawing measure.
fn dimensioned(doc: &Document) -> Vec<String> {
    doc.drawings[0]
        .dimensions
        .iter()
        .flat_map(|d| d.kind.references())
        .map(|r| match r {
            crate::model_ref::Reference::Edge(e) => e.name.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn origin(occurrence: u64, name: &str, pick: [f64; 3]) -> Value {
    json!({"occurrence": occurrence, "snap": {"type": "edge", "pick": pick, "edge": name}})
}

/// `doc` as a build with poles saved it, with one joint between `a` and `b`.
fn joined(doc: &Document, a: Value, b: Value) -> Value {
    let mut file = saved(doc, By::Poles);
    file["assembly"] = json!({"joints": [{"id": 900, "name": "hinge", "kind": "rigid", "a": a, "b": b}], "origins": [{"name": "tip", "origin": a}]});
    file
}

/// Each reference of a joint is read once, by its own part: a name already brought to today's
/// is not read again as an older one, whatever point is saved with it.
#[test]
fn a_joint_is_followed_once() {
    for stale in [NOWHERE, SOUTH] {
        let doc = design(vec![ball(), side_cut()]);
        // The northern piece, by the one number only builds with poles gave.
        let opened = open(&joined(&doc, origin(0, "F1:side~3", stale), origin(0, "F1:side~3", stale)));
        let again = open(&serde_json::from_str(&opened.to_json()).unwrap());
        for doc in [&opened, &again] {
            assert!(doc.load_warnings.is_empty(), "{:?}", doc.load_warnings);
            let joint = &doc.assembly.joints[0];
            for side in [&joint.a, &joint.b, &doc.assembly.origins[0].origin] {
                assert_eq!(side.snap.face_names(), ["F1:side~2"], "{stale:?}");
                assert!(height(doc, "F1:side~2", Vec3::new(stale[0], stale[1], stale[2])) > 0.0);
            }
        }
    }
}

/// A joint side whose part is gone reads no other part's edges: it waits, and is found when the
/// part is back.
#[test]
fn a_joint_on_a_part_that_is_gone_waits_for_it() {
    let doc = design(vec![ball(), side_cut()]);
    let opened = open(&joined(&doc, origin(7, "F1:side~3", NORTH), origin(0, "F1:side~3", NORTH)));
    assert_eq!(opened.assembly.joints[0].a.snap.face_names(), ["?????F1:side~3"]);
    assert_eq!(opened.assembly.joints[0].b.snap.face_names(), ["F1:side~2"]);
    let mut file: Value = serde_json::from_str(&opened.to_json()).unwrap();
    file["assembly"]["joints"][0]["a"]["occurrence"] = json!(0);
    file["assembly"]["origins"][0]["origin"]["occurrence"] = json!(0);
    let back = open(&file);
    assert_eq!(back.assembly.joints[0].a.snap.face_names(), ["F1:side~2"]);
    assert!(back.load_warnings.is_empty(), "{:?}", back.load_warnings);
}

/// Every name a joint origin's snap holds is visited, once: the face across a round face's end,
/// where the pick on the round face says nothing, and the snap nested between two walls.
#[test]
fn every_name_of_a_joint_origin_is_visited_once() {
    let circle = json!({"type": "circle_center", "pick": [1.0, 2.0, 3.0], "face": "F2:bore#1", "end": "F1:top#2",
        "x": {"reference": {"type": "circle_center", "name": "F3:bore#1", "end": "F1:top#1"}}});
    let mut v = json!({"occurrence": 4, "inside": [5, 6], "snap": {"type": "between_faces",
        "a": {"pick": [0.0, 0.0, 0.0], "face": "F1:side#1"}, "b": {"pick": [9.0, 0.0, 0.0], "face": "F1:side#2"}, "snap": circle}});
    let names: crate::joints::JointOrigin = serde_json::from_value(v.clone()).unwrap();
    let mut seen = Vec::new();
    visit(&mut v, Around::default(), &mut |s| {
        assert_eq!(s.part, Some(6), "{}", s.name);
        seen.push((s.name.clone(), s.at.map(|p| p.x)));
    });
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    let mut all: Vec<String> = names.snap.face_names().into_iter().cloned().collect();
    all.sort();
    assert_eq!(seen.iter().map(|s| s.0.clone()).collect::<Vec<_>>(), all);
    let at = |name: &str| seen.iter().find(|s| s.0 == name).unwrap().1;
    assert_eq!((at("F2:bore#1"), at("F1:top#2"), at("F1:top#1")), (Some(1.0), None, None));
    assert_eq!((at("F1:side#1"), at("F1:side#2")), (Some(0.0), Some(9.0)));
}

/// The frame between two walls takes its z from the wall whose name comes second: renumbering
/// that swaps their order leaves the frame as it was, there and back again.
#[test]
fn renumbered_walls_do_not_turn_the_frame_between_them_around() {
    use crate::joints::{FacePick, JointOrigin, Snap, resolve_origin, walls_in_order};
    let mut v =
        json!({"type": "between_faces", "a": {"pick": [0.0, 0.0, 0.0], "face": "F1:side#1"}, "b": {"pick": [9.0, 0.0, 0.0], "face": "F1:side#2"}});
    let last = |v: &Value| {
        let [a, b] = walls(v.as_object().unwrap()).unwrap();
        walls_in_order(&a, &b).1.pick.x
    };
    assert_eq!(last(&v), 9.0);
    for (turned, first) in [(true, "F1:side#2"), (false, "F1:side#1")] {
        visit(&mut v, Around::default(), &mut |s| {
            let now = if s.name.ends_with('1') { "F1:side#2" } else { "F1:side#1" };
            *s.name = now.into();
        });
        assert_eq!((v["a"]["face"].as_str(), last(&v)), (Some(first), 9.0));
        assert_eq!(v["b"].get("last").is_some(), turned);
        assert!(v["a"].get("last").is_none());
        // What opening the design warns an older build does not know.
        assert_eq!(kept_walls(&v), usize::from(turned));
    }
    // What the mark does to the frame a joint gets.
    let doc = design(vec![json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "9", "width": "4", "height": "4", "operation": "new_body"})]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let z = |marked: bool| {
        let a = FacePick { last: marked, ..FacePick::new(Vec3::new(0.0, 2.0, 2.0), "F1:-x") };
        let b = FacePick::new(Vec3::new(9.0, 2.0, 2.0), "F1:+x");
        // In name order `+x` comes first, so `-x` gives the z either way; then `+x` by its mark.
        let (a, b) = if marked { (FacePick { last: false, ..a }, FacePick { last: true, ..b }) } else { (a, b) };
        resolve_origin(&doc, &model.state(), &JointOrigin::new(0, Snap::BetweenFaces { a, b, snap: None })).unwrap()
    };
    let (plain, marked) = (z(false), z(true));
    assert_eq!((plain[2][0], marked[2][0]), (-1.0, 1.0));
    assert_eq!(plain[3], marked[3]);
}

/// What decides between several meanings of a name: a point on exactly one, with every other
/// one measured, and no pole at it. A measurement that fails leaves the name waiting.
#[test]
fn a_name_is_never_decided_by_a_point_that_could_not_be_measured() {
    use Witness::{Off, On, Unknown};
    let of = |a, b, poles: &[Witness], failing| {
        choose("n~2", &[("n~1".into(), a), ("n~2".into(), b)], &poles.iter().copied().map(Some).collect::<Vec<_>>(), failing)
    };
    assert_eq!(of(Some(On), Some(Off), &[], false), Now::Named("n~1".into()));
    assert_eq!(of(Some(Off), Some(On), &[Off], true), Now::Kept);
    assert_eq!(of(Some(On), Some(Unknown), &[], false), Now::Wait);
    assert_eq!(of(Some(Off), Some(Unknown), &[], false), Now::Wait);
    assert_eq!(of(Some(On), Some(Off), &[Unknown], false), Now::Wait);
    assert_eq!(of(Some(On), Some(Off), &[On], false), Now::PickAgain);
    assert_eq!(of(Some(On), Some(On), &[], false), Now::PickAgain);
    assert_eq!(of(None, None, &[], false), Now::PickAgain);
    assert_eq!(of(None, None, &[], true), Now::Wait);
    // One meaning, and nothing to measure it by: enough, unless what it was read on may lack a
    // feature that fails.
    let one = |now: &str, at, failing| choose("n~2", &[(now.into(), at)], &[], failing);
    assert_eq!(one("n~1", None, false), Now::Named("n~1".into()));
    assert_eq!(one("n~1", None, true), Now::Wait);
    assert_eq!(one("n~1", Some(On), true), Now::Named("n~1".into()));
    assert_eq!(one("n~2", Some(On), true), Now::Kept);
    // Spelled the same it may be another piece's number by now.
    assert_eq!(one("n~2", None, true), Now::Wait);
}

/// The same for a name whose number is gone, which only the pieces of its faces answer to.
#[test]
fn a_lost_number_is_recovered_only_by_what_was_measured() {
    use Witness::{Off, On, Unknown};
    let of =
        |like: &[(&str, Option<Witness>)], failing| recover("n~5", &like.iter().map(|&(now, at)| (now.to_string(), at)).collect::<Vec<_>>(), failing);
    let pieces = |a, b| [("n~1", a), ("n~2", b)];
    let first = || Now::Named("n~1".into());
    assert_eq!(of(&pieces(Some(On), Some(Off)), false), first());
    assert_eq!(of(&pieces(Some(On), Some(Off)), true), first());
    assert_eq!(of(&pieces(Some(On), Some(Unknown)), false), Now::Wait);
    assert_eq!(of(&pieces(Some(Off), Some(Unknown)), false), Now::Wait);
    // A point on neither, or on both, tells nothing by being there.
    for at in [Some(Off), Some(On), None] {
        assert_eq!(of(&pieces(at, at), false), Now::PickAgain, "{at:?}");
    }
    assert_eq!(of(&pieces(None, None), true), Now::Wait);
    // Being the only one left says no more, whatever its number is.
    for name in ["n", "n~1", "n~5"] {
        let only = |at, failing| of(&[(name, at)], failing);
        let found = if name == "n~5" { Now::Kept } else { Now::Named(name.into()) };
        assert_eq!((only(Some(On), false), only(Some(On), true)), (found.clone(), found), "{name}");
        assert_eq!((only(Some(Unknown), false), only(Some(Unknown), true)), (Now::Wait, Now::Wait), "{name}");
        for at in [None, Some(Off)] {
            assert_eq!((only(at, false), only(at, true)), (Now::PickAgain, Now::Wait), "{name}: {at:?}");
        }
    }
    assert_eq!((of(&[], false), of(&[], true)), (Now::PickAgain, Now::Wait));
}

fn block(x: f64, length: &str, operation: &str) -> Value {
    json!({"type": "box", "corner": [x, 0.0, 0.0], "length": length, "width": "10", "height": "10", "operation": operation})
}

/// The one edge left of two that a number told apart is the one a selection was saved with only
/// where its point is on it: the right-hand stretch cut away is not the left-hand one.
#[test]
fn the_one_edge_left_is_not_taken_for_one_cut_away() {
    const LOST: &str = "F1:+y|F1:+z~2";
    // The box alone, and a longer one whose right-hand end a later edit cut off.
    for features in [vec![block(0.0, "40", "new_body")], vec![block(0.0, "100", "new_body"), block(40.0, "60", "cut")]] {
        let doc = design(features);
        let body = only_body(&doc);
        for (at, want) in [([80.0, 10.0, 10.0], "??F1:+y|F1:+z~2"), ([20.0, 10.0, 10.0], "F1:+y|F1:+z")] {
            let there = Vec3::new(at[0], at[1], at[2]);
            let finds = |name: &str| crate::name_lookup::locate_edge(&body, name, there).is_ok();
            assert_eq!(finds(LOST), at[0] < 40.0, "the lookup before");
            let mut opened = open(&selecting(saved(&doc, By::Poles), &body.name, LOST, at));
            for turn in ["opened", "saved and opened again"] {
                assert_eq!(selected(&opened), want, "{turn}, picked at {at:?}");
                assert_eq!(finds(selected(&opened)), at[0] < 40.0, "{turn}, picked at {at:?}");
                opened = open(&serde_json::from_str(&opened.to_json()).unwrap());
            }
        }
    }
    // Without a point nothing tells which it was.
    let mut doc = design(vec![block(0.0, "40", "new_body")]);
    doc.drawings.push(Arc::new(measured(&doc, &[LOST])));
    assert_eq!(dimensioned(&open(&saved(&doc, By::Poles))), ["??F1:+y|F1:+z~2"]);
}

/// A name with a piece of a face that is whole now is not the whole edge's, though the point is on
/// it: a lookup asks for it to be picked again, and so does opening the design.
#[test]
fn a_piece_of_an_edge_that_is_whole_again_is_not_widened_to_it() {
    const PIECE: &str = "F1:+y#1|F1:+z";
    let doc = design(vec![block(0.0, "40", "new_body")]);
    let body = only_body(&doc);
    let at = [20.0, 10.0, 10.0];
    let finds = |name: &str| crate::name_lookup::locate_edge(&body, name, Vec3::new(at[0], at[1], at[2])).is_ok();
    assert!(finds("F1:+y|F1:+z") && !finds(PIECE), "the lookup before");
    let mut opened = open(&selecting(saved(&doc, By::Poles), &body.name, PIECE, at));
    for turn in ["opened", "saved and opened again"] {
        assert_eq!(selected(&opened), "??F1:+y#1|F1:+z", "{turn}");
        assert!(!finds(selected(&opened)), "{turn}");
        opened = open(&serde_json::from_str(&opened.to_json()).unwrap());
    }
}

/// A point just as far from the one edge left as a pick reaches is not on it, for the lookup and
/// for what follows the name alike: past its end, one representable step nearer is.
#[test]
fn a_point_at_the_reach_of_a_pick_leaves_a_lost_number_to_pick_again() {
    const LOST: &str = "F1:+y|F1:+z~2";
    let doc = design(vec![block(0.0, "40", "new_body")]);
    let body = only_body(&doc);
    let reach = crate::pick_reach(&body);
    let left = crate::naming::edge_names(&body).iter().position(|n| n == "F1:+y|F1:+z").unwrap();
    for (d, on) in [(reach.next_down(), true), (reach, false), (reach.next_up(), false)] {
        let at = Vec3::new(-d, 10.0, 10.0);
        assert_eq!(solidcraft_kernel::edge_distance(&body.body, left, at).unwrap(), Some(d));
        assert_eq!(solidcraft_kernel::edge_closest_point(&body.body, left, at).unwrap().unwrap().dist(at), d);
        assert_eq!(crate::name_lookup::locate_edge(&body, LOST, at).is_ok(), on, "the lookup before, {d} off");
        let want = if on { "F1:+y|F1:+z" } else { "??F1:+y|F1:+z~2" };
        let mut opened = open(&selecting(saved(&doc, By::Poles), &body.name, LOST, [at.x, at.y, at.z]));
        for turn in ["opened", "saved and opened again"] {
            assert_eq!(opened.named_selections[0].items[0]["point"][0].as_f64(), Some(at.x), "{turn}: the same point");
            assert_eq!(selected(&opened), want, "{turn}, {d} off");
            assert_eq!(crate::name_lookup::locate_edge(&body, selected(&opened), at).is_ok(), on, "{turn}, {d} off");
            opened = open(&serde_json::from_str(&opened.to_json()).unwrap());
        }
    }
}

/// What a pick can take, a followed name can find: a point on a round wall's own seam is on that
/// edge, as [`crate::name_lookup::locate_edge`] takes it. A point that cannot be measured leaves the name
/// waiting.
///
/// Test change: this was `a_seam_is_not_what_a_lost_number_was_on` and expected the seam to be off, because
/// the lookup then left seams out. The lookup reads a seam off its drawn line now, so a user can pick it. The
/// ball's seam is the half circle x² + z² = 50², y = 0, x > 0, cut off at x = 20; `north` is (10, 0, √2400)
/// on it, so its distance is 0: `On`.
#[test]
fn a_lost_number_on_a_walls_own_seam_is_found_there() {
    let body = only_body(&design(vec![ball(), side_cut()]));
    let north = Vec3::new(NORTH[0], NORTH[1], NORTH[2]);
    let edges = 0..body.body.edge_count();
    let seams: Vec<usize> = edges.filter(|&i| witness(&body, Entity::Edge(i), north) == Witness::On).collect();
    assert_eq!(seams.len(), 1);
    let seam = Entity::Edge(seams[0]);
    assert_eq!(lost_witness(&body, seam, north), Witness::On);
    assert_eq!(lost_witness(&body, seam, Vec3::new(f64::NAN, 0.0, 0.0)), Witness::Unknown);
}

/// A circle of radius 10 about (`x`, 0) swept 40 up from the ground along a rail that draws it in to 5 along X
/// (decision 128): its wall was two halves, which met on its seam, from (`x` + 10, 0, 0) to (`x` + 5, 0, 40), and
/// on an edge opposite that is gone. The body and the wall's name.
fn stretched(x: f64) -> (Document, ModelBody, String) {
    use solidcraft_sketch::Sketch;
    use solidcraft_values::Vec2;
    let mut doc = Document::new("stretched circle");
    let mut sketch = |plane: &str, sketch: Sketch| {
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: plane.into() }, sketch }, None).unwrap()
    };
    let line = |a: Vec2, b: Vec2, id: &str| {
        let mut sk = Sketch::new();
        let (a, b) = (sk.add_point(a, None).unwrap(), sk.add_point(b, None).unwrap());
        sk.add_line_pts(a, b, Some(id)).unwrap();
        sk
    };
    let mut circle = Sketch::new();
    circle.add_circle(Vec2::new(x, 0.0), 10.0, None, Some("c")).unwrap();
    let profile = sketch("XY", circle);
    // In the XZ plane a sketch's y runs down world Z.
    let path = sketch("XZ", line(Vec2::new(x, 0.0), Vec2::new(x, -40.0), "up"));
    let rail = sketch("XZ", line(Vec2::new(x + 10.0, 0.0), Vec2::new(x + 5.0, -40.0), "in"));
    let sweep = json!({"type": "sweep", "sketch": profile, "profiles": {"type": "all"}, "path_sketch": path, "path": ["up"], "operation": "new_body",
        "rails": [{"sketch": rail, "curves": ["in"]}], "rail_fit": "stretch"});
    let id = doc.add_feature(kind(sweep), None).unwrap();
    let body = only_body(&doc);
    (doc, body, format!("F{id}:side:c"))
}

/// `name` picked at `at` on `body` of `doc`, by a design solidcore saved before edges were numbered by exact points.
fn picked_on_halves(doc: &Document, body: &ModelBody, name: &str, at: Vec3) -> Document {
    let mut file = selecting(saved(doc, By::EarlyScx), &body.name, name, [at.x, at.y, at.z]);
    file.as_object_mut().unwrap().remove("kernel");
    file["named_selections"][0]["items"][0].as_object_mut().unwrap().remove("made_by");
    open(&file)
}

/// A point at the end of a wall's seam is on the rim too. The former name of the seam still finds the seam there and
/// the rim's the rim, in the lookup and as the design opens; a name that says neither is to be picked again.
#[test]
fn a_point_where_a_seam_meets_a_rim_is_told_by_the_name() {
    let (doc, body, wall) = stretched(0.0);
    let names = crate::naming::edge_names(&body);
    let start = wall.replace("side:c", "start");
    let edge = |name: &str| names.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name}: {names:?}"));
    let (seam, rim) = (edge(&wall), edge(&format!("{wall}|{start}")));
    let end = Vec3::new(10.0, 0.0, 0.0);
    for e in [seam, rim] {
        assert_eq!(crate::name_lookup::pick_on_edge(&body, e, end), Some(true), "{}", names[e]);
    }
    let halves = format!("{wall}#1|{wall}#2~1");
    let half_rim = format!("{wall}#1|{start}");
    for (name, at, want) in [(&halves, end, seam), (&halves, Vec3::new(7.5, 0.0, 20.0), seam), (&half_rim, end, rim)] {
        let hit = crate::name_lookup::locate_edge(&body, name, at).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((hit.edge, hit.on_point), (want, true), "{name}");
        let opened = picked_on_halves(&doc, &body, name, at);
        let hit = crate::name_lookup::locate_edge(&body, selected(&opened), at).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((hit.edge, hit.on_point), (want, true), "{name}: opened as {}", selected(&opened));
    }
    // On a ball cut at x = 20, where a piece of its seam ends on the cut's circle: a number nothing has says neither.
    let doc = design(vec![ball(), side_cut()]);
    let body = only_body(&doc);
    let end = Vec3::new(20.0, 0.0, 2100f64.sqrt());
    let on = (0..body.body.edge_count()).filter(|&e| crate::name_lookup::pick_on_edge(&body, e, end) == Some(true)).count();
    assert!(on >= 2, "the seam and the circle: {on}");
    assert!(crate::name_lookup::locate_edge(&body, "F1:side~9", end).is_err());
    let opened = open(&selecting(saved(&doc, By::Poles), &body.name, "F1:side~9", [end.x, end.y, end.z]));
    assert_eq!(selected(&opened), "??F1:side~9");
}

/// The circle moved along X after its seam was picked, so that the saved point is on the far side of the wall, away
/// from the seam: on no edge half way up, and on the rim at the ground. The pick is neither moved to the seam nor to
/// the rim.
#[test]
fn a_seam_that_moved_away_from_its_saved_point_is_to_be_picked_again() {
    for (moved, at, on_rim) in [(15.0, Vec3::new(7.5, 0.0, 20.0), false), (20.0, Vec3::new(10.0, 0.0, 0.0), true)] {
        let (_, before, wall) = stretched(0.0);
        let halves = format!("{wall}#1|{wall}#2~1");
        assert!(crate::name_lookup::locate_edge(&before, &halves, at).is_ok(), "on the seam when it was picked");
        let (doc, body, _) = stretched(moved);
        let names = crate::naming::edge_names(&body);
        let on: Vec<&String> =
            (0..names.len()).filter(|&e| crate::name_lookup::pick_on_edge(&body, e, at) == Some(true)).map(|e| &names[e]).collect();
        assert_eq!(on.len(), usize::from(on_rim), "{on:?}");
        assert!(!on.contains(&&wall), "the seam is elsewhere: {on:?}");
        assert!(crate::name_lookup::locate_edge(&body, &halves, at).is_err(), "moved {moved}");
        let mut opened = picked_on_halves(&doc, &body, &halves, at);
        for turn in ["opened", "saved and opened again"] {
            assert_eq!(selected(&opened), format!("??{halves}"), "{turn}, moved {moved}");
            opened = open(&serde_json::from_str(&opened.to_json()).unwrap());
        }
    }
}

/// An edge whose other face is gone is found by its point alone. A body the point could not be
/// taken into may hold it all the same, also where another body does.
#[test]
fn a_body_whose_frame_is_missing_may_hold_the_edge() {
    let doc = design(vec![block(0.0, "100", "new_body"), block(40.0, "20", "cut")]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let (name, at) = ("F1:+z|F2:lost~2", Vec3::new(20.0, 10.0, 10.0));
    let holding = state.bodies.iter().find(|b| crate::name_lookup::locate_edge(b, name, at).is_ok()).expect("one body has the edge").name.clone();
    let come_to = |name: &str, lacks: &dyn Fn(&ModelBody) -> bool| {
        let states = States { own: &state, others: &Vec::new, before: &|_| None, failing: &|_, _| false };
        find_again(
            &states,
            &Follow {
                owner: &|_| true,
                name,
                at: Some(at),
                frame: &|b, p| (!lacks(b)).then_some(p),
                own_rules: false,
                seams: None,
                gone_since: &|_| true,
            },
        )
    };
    assert_eq!(come_to(name, &|_| false), Now::Named("F1:+y#[F1:-x,F2:-x]|F1:+z#[F1:-x,F2:-x]".into()));
    assert_eq!(come_to(name, &|b| b.name == holding), Now::Wait);
    assert_eq!(come_to(name, &|b| b.name != holding), Now::Wait, "another owner may hold it too");
    // Nothing of the name on either body: neither can hold it.
    assert_eq!(come_to("F8:+z|F9:lost~2", &|_| true), Now::PickAgain);
}

/// A design linked while another build numbered its faces says so as it opens; its names stay.
#[test]
fn the_numbers_a_linked_design_gave_are_told_of() {
    let mut doc = design(vec![block(0.0, "40", "new_body")]);
    for (name, told) in [("F1:+z#2", true), ("F1:+z", false)] {
        doc.features[0].link_faces = std::sync::Arc::new(vec![vec![name.into()]]);
        for (by, told) in [(By::Poles, told), (By::ThisBuild, false)] {
            let opened = open(&saved(&doc, by));
            assert_eq!(*opened.features[0].link_faces, [[name]]);
            assert_eq!(opened.load_warnings.iter().any(|w| w.contains("check it after an update")), told, "{name}: {:?}", opened.load_warnings);
        }
    }
}

/// A box a cut leaves in two bodies, both with a piece of its top: a pick on one piece finds it
/// again, unless the other could not be measured.
#[test]
fn a_piece_that_could_not_be_measured_leaves_the_name_waiting() {
    let doc = design(vec![block(0.0, "100", "new_body"), block(40.0, "20", "cut")]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    assert_eq!(state.bodies.len(), 2);
    let on = |b: &ModelBody, p: Vec3| (0..b.body.face_count()).any(|f| b.body.point_lies_on_face(f, p, 1e-6).unwrap().is_some());
    for (name, at) in [("F1:+z#9", Vec3::new(20.0, 5.0, 10.0)), ("F1:+y|F1:+z~9", Vec3::new(20.0, 10.0, 10.0))] {
        let come_to = |measured: bool| {
            let states = States { own: &state, others: &Vec::new, before: &|_| None, failing: &|_, _| false };
            let frame = |b: &ModelBody, p: Vec3| (measured || on(b, p)).then_some(p);
            find_again(&states, &Follow { owner: &|_| true, name, at: Some(at), frame: &frame, own_rules: false, seams: None, gone_since: &|_| true })
        };
        assert!(matches!(come_to(true), Now::Named(_)), "{name}: {:?}", come_to(true));
        assert_eq!(come_to(false), Now::Wait, "{name}");
    }
}

/// What a failing feature cannot have changed keeps its names; what it can waits, also where the
/// number is spelled as today's.
#[test]
fn a_failing_feature_holds_back_only_the_bodies_it_may_change() {
    let mut doc = design(vec![ball(), side_cut()]);
    let far = json!({"type": "box", "corner": [500.0, 0.0, 0.0], "length": "5", "width": "5", "height": "5", "operation": "new_body"});
    doc.add_feature(kind(far), None).unwrap();
    let bodies: Vec<String> = {
        let mut model = Model::new();
        model.evaluate(&doc);
        model.state().bodies.iter().map(|b| b.name.clone()).collect()
    };
    for (body, want) in [(&bodies[1], "F1:side~2"), (&bodies[0], "?????F1:side~3")] {
        let mut doc = doc.clone();
        doc.add_feature(kind(json!({"type": "shell", "body": body, "faces": [], "thickness": "no_such_parameter"})), None).unwrap();
        round(&mut doc, "F1:side~3", NOWHERE);
        let opened = open(&saved(&doc, By::Poles));
        assert_eq!(last_name(&opened), want, "a shell of {body} fails");
    }
}

/// `file` with a selection kept of the edge `name` of `body`, which the first feature made,
/// picked at `at`.
fn selecting(mut file: Value, body: &str, name: &str, at: [f64; 3]) -> Value {
    let item = json!({"type": "edge", "body": body, "index": 0, "point": at, "name": name, "made_by": 1});
    file["named_selections"] = json!([{"name": "F1:side~2", "items": [item]}]);
    file
}

fn selected(doc: &Document) -> &str {
    assert_eq!(doc.named_selections[0].name, "F1:side~2", "a label");
    doc.named_selections[0].items[0]["name"].as_str().unwrap()
}

fn only_body(doc: &Document) -> ModelBody {
    let mut model = Model::new();
    model.evaluate(doc);
    model.state().bodies[0].clone()
}

/// A saved selection is the only numbered reference of a design: it is followed as any other.
#[test]
fn a_named_selection_follows_its_edge() {
    let doc = design(vec![ball(), side_cut()]);
    let body = only_body(&doc).name;
    for (at, want) in [(SOUTH, "F1:side~1"), (NORTH, "F1:side~2"), (NOWHERE, "??F1:side~2")] {
        let opened = open(&selecting(saved(&doc, By::Poles), &body, "F1:side~2", at));
        let again = open(&serde_json::from_str(&opened.to_json()).unwrap());
        assert_eq!((selected(&opened), selected(&again)), (want, want));
        assert_eq!(opened.load_warnings.iter().any(|w| w.contains("named selection")), want.starts_with('?'), "{:?}", opened.load_warnings);
    }
    // One of a body gone since is another body's name by now, and says nothing.
    let mut gone = selecting(saved(&doc, By::Poles), &body, "F1:side~2", SOUTH);
    gone["named_selections"][0]["items"][0]["gone"] = json!(true);
    assert_eq!(selected(&open(&gone)), "F1:side~2");
}

/// A saved selection says its body and its point as the assembled design has them.
#[test]
fn a_named_selection_is_read_in_the_assembled_design() {
    let mut doc = design(vec![ball(), side_cut()]);
    let part = doc.add_component(Some("part"), 0).unwrap();
    doc.features.iter_mut().for_each(|f| f.component = part);
    // Turned half round about x, so that south is up, and set aside.
    for x in [300.0, 600.0] {
        doc.add_occurrence(part, 0, [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [x, 0.0, 0.0, 1.0]]).unwrap();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let frames = doc.body_frames(&model.state());
    assert!(frames.len() >= 2);
    for (name, _, _, m) in frames {
        for (at, want) in [(SOUTH, "F1:side~1"), (NORTH, "F1:side~2")] {
            let world = crate::apply_point(&m, Vec3::new(at[0], at[1], at[2]));
            let opened = open(&selecting(saved(&doc, By::Poles), &name, "F1:side~2", [world.x, world.y, world.z]));
            assert_eq!(selected(&opened), want, "{name}");
        }
    }
}

/// A reference in a list of the design's waits there, and is found in a later pass.
#[test]
fn a_waiting_name_in_a_list_is_looked_for_again() {
    let doc = design(vec![ball(), side_cut()]);
    let mut file = selecting(saved(&doc, By::Poles), &only_body(&doc).name, "F1:side~3", NOWHERE);
    let width = file["features"][1]["width"].clone();
    file["features"][1]["width"] = json!("no_such_parameter");
    let opened = open(&file);
    assert_eq!(selected(&opened), "?????F1:side~3");
    let mut file: Value = serde_json::from_str(&opened.to_json()).unwrap();
    file["features"][1]["width"] = width;
    let back = open(&file);
    assert_eq!(selected(&back), "F1:side~2");
    assert!(back.load_warnings.is_empty(), "{:?}", back.load_warnings);
}

/// A weld on the old number is built on the edge it was picked on: following its parts goes by
/// the name and saves the point it finds, so a name left behind moved the weld for good.
#[test]
fn a_weld_stays_on_its_edge() {
    use crate::weld::{WeldPick, WeldRecord, WeldSettings};
    let mut doc = design(vec![ball(), side_cut()]);
    let body = only_body(&doc);
    for (at, want) in [(SOUTH, "F1:side~1"), (NORTH, "F1:side~2"), (NOWHERE, "??F1:side~2")] {
        let pick: WeldPick = serde_json::from_value(json!({"edge": at, "body": body.name, "index": 0, "name": "F1:side~2"})).unwrap();
        let settings = WeldSettings { picks: [("line".to_string(), vec![pick])].into(), ..WeldSettings::default() };
        let record = WeldRecord {
            id: 900,
            number: 1,
            label: Some("F1:side~2".into()),
            settings,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
        };
        doc.welds = vec![record];
        let opened = open(&saved(&doc, By::Poles));
        let again = open(&serde_json::from_str(&opened.to_json()).unwrap());
        for doc in [&opened, &again] {
            let weld = &doc.welds[0];
            assert_eq!((weld.settings.picks["line"][0].name.as_deref(), weld.label.as_deref()), (Some(want), Some("F1:side~2")));
            match crate::weld_follow::follow_picks(&weld.settings, &[&body]) {
                Ok(now) => assert_eq!(now.picks["line"][0].edge.unwrap()[2] > 0.0, at == NORTH, "{want}"),
                Err(_) => assert_eq!(at, NOWHERE),
            }
        }
    }
}

/// A canvas on a face whose number is gone is on the face its pick is on.
#[test]
fn a_canvas_follows_the_face_it_is_on() {
    let doc = design(vec![ball(), side_cut()]);
    let plane = json!({"origin": [20.0, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]});
    for (on, want) in [([20.0, 0.0, 0.0], "F2:-x"), ([20.0, 9.0, 200.0], "??F2:-x#2")] {
        let mut file = saved(&doc, By::Poles);
        file["canvases"] = json!([{"id": 900, "name": "F1:side~2", "format": "png", "pixels": [1, 1], "center": [0.0, 0.0], "width": 10.0,
            "plane": {"type": "face", "plane": plane, "at": on, "name": "F2:-x#2"}}]);
        let opened = open(&file);
        let crate::PlaneRef::Face { name, .. } = &opened.canvases[0].plane else { panic!("{:?}", opened.canvases[0].plane) };
        assert_eq!((name.as_deref(), opened.canvases[0].name.as_str()), (Some(want), "F1:side~2"));
    }
}

/// Every list beside the timeline that holds references is walked, each name with the body and
/// the point its record says, in the coordinates it says them in; labels and what other tools
/// keep are not references.
#[test]
fn the_lists_of_a_design_are_walked_by_what_their_records_say() {
    let p = [1.0, 2.0, 3.0];
    let sections = json!({
        "welds": [{"number": 1, "label": "L~1", "settings": {"face": "L~2", "picks": {"point": [
            {"face": p, "body": "A", "index": 0, "name": "weld#1", "from_edges": {"edges": ["from~1", "from~2"], "inward": [1.0, 2.0]}}]}}}],
        "appearances": {"bodies": {"L~3": {"name": "L~3"}}, "faces": [{"body": "A", "point": p, "look": {"name": "L~4"}, "name": "look#1"}]},
        "links": {"5": {"path": "L~5", "importer": {"options": {"edge": "L~6"}}, "inherited": [
            {"material": "", "faces": [{"body": "A", "point": p, "look": {"name": "L~4"}, "name": "linked#1"}]}]}},
        "print_faces": {"A": {"body": "A", "origin_feature": 1, "name": "print#1", "point": p}},
        "bend_notes": [{"id": 7, "at": p, "face": {"body": "A", "origin_feature": 1, "name": "bend#1"}}],
        "canvases": [{"name": "L~7", "plane": {"type": "face", "at": [9.0, 9.0, 9.0], "name": "canvas#1", "anchor": {"path": [4], "author_path": [],
            "target": {"body": "A", "origin_feature": 1, "name": "target#1", "point": p}}}}],
        "assembly": {"joints": [{"name": "L~8", "cam": {"profile": {"type": "edges", "occurrence": 4, "picks": [p], "names": ["cam~1"]}}}]},
        "metadata": {"tool": {"type": "edge", "at": p, "name": "L~9", "edge": "L~9"}},
        "plugin_data_omissions": [{"type": "edge", "at": p, "name": "L~10"}],
    });
    let mut seen: Vec<(String, Option<String>, bool, Frame, Option<u64>)> = Vec::new();
    for (key, section) in sections.as_object().unwrap() {
        if !beside_timeline(key) {
            continue;
        }
        visit_section(&mut section.clone(), key, &mut |_, s| {
            assert!(s.at.is_none_or(|at| at == Vec3::new(1.0, 2.0, 3.0)), "{}: {:?}", s.name, s.at);
            seen.push((s.name.clone(), s.body.map(str::to_string), s.at.is_some(), s.frame, s.part));
        });
    }
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    let on = |name: &str, at: bool, frame: Frame| (name.to_string(), Some("A".to_string()), at, frame, None);
    let want = vec![
        on("bend#1", false, Frame::Component),
        ("cam~1".into(), None, true, Frame::Component, Some(4)),
        on("canvas#1", true, Frame::Body),
        on("from~1", false, Frame::World),
        on("from~2", false, Frame::World),
        on("linked#1", true, Frame::Body),
        on("look#1", true, Frame::Body),
        on("print#1", true, Frame::Body),
        on("target#1", true, Frame::Body),
        on("weld#1", true, Frame::World),
    ];
    assert_eq!(seen, want);
    // An edge of a Form's wire support is on the support's body, which the edge does not say.
    let mut wire =
        json!({"type": "form", "definition": {"pipe": {"source": {"kind": "wire", "body": "A", "edges": [{"name": "wire~1", "pick": p}]}}}});
    let mut wired = Vec::new();
    visit_feature(&mut wire, &[], &mut |s| wired.push((s.name.clone(), s.body.map(str::to_string), s.at.is_some())));
    assert_eq!(wired, [("wire~1".to_string(), Some("A".to_string()), true)]);
}

/// A reference after a feature that fails is not read by the numbers of the body that feature
/// left unmade: it waits through a save, finding nothing, and is found once the feature works.
#[test]
fn a_reference_behind_a_failing_feature_waits_for_it() {
    let mut doc = design(vec![ball(), side_cut()]);
    round(&mut doc, "F1:side~3", NOWHERE);
    let mut file = saved(&doc, By::Poles);
    let width = file["features"][1]["width"].clone();
    file["features"][1]["width"] = json!("no_such_parameter");
    let mut opened = open(&file);
    for _ in 0..2 {
        assert_eq!(last_name(&opened), "?????F1:side~3");
        assert!(opened.load_warnings.iter().any(|w| w.contains("looked for again")), "{:?}", opened.load_warnings);
        file = serde_json::from_str(&opened.to_json()).unwrap();
        opened = open(&file);
    }
    file["features"][1]["width"] = width;
    let back = open(&file);
    assert_eq!(last_name(&back), "F1:side~2");
    assert!(back.load_warnings.is_empty(), "{:?}", back.load_warnings);
    let built = crate::features_built_here();
    assert_eq!(last_name(&open(&serde_json::from_str(&back.to_json()).unwrap())), "F1:side~2");
    assert_eq!(crate::features_built_here(), built, "nothing is left to look for");
}

/// A number nothing answers to on a body that is there is not left to meet a later edge; one
/// whose faces and point still find one edge gets that edge's name.
#[test]
fn a_name_no_numbering_has_is_found_by_its_faces_and_point_or_picked_again() {
    // The ball's seam ends in the cut's rim, which is two edges.
    let rim = [20.0, 45.825_756_949_558_4, 0.0];
    for (name, at, want) in [
        ("F1:side|F2:-x~5", rim, "F1:side|F2:-x~2"),
        // A point on no piece tells none from the others by being there.
        ("F1:side|F2:-x~5", NOWHERE, "??F1:side|F2:-x~5"),
        // A lookup finds no edge of one face by its point.
        ("F1:side~7", NORTH, "??F1:side~7"),
        ("F2:+y|F2:-x~2", NOWHERE, "??F2:+y|F2:-x~2"),
    ] {
        let mut doc = design(vec![ball(), side_cut()]);
        round(&mut doc, name, at);
        assert_eq!(last_name(&open(&saved(&doc, By::Poles))), want, "{name}");
    }
    // A dimension saves no point to choose a piece by.
    let mut doc = design(vec![ball(), side_cut()]);
    doc.drawings.push(Arc::new(measured(&doc, &["F1:side|F2:-x~5"])));
    assert_eq!(dimensioned(&open(&saved(&doc, By::Poles))), ["??F1:side|F2:-x~5"]);
}

/// Both sides of a joint between two placements of one part are read on that part's own body, in
/// its own coordinates, not on another part's edge of the same name; a pick placed through an
/// occurrence, at any depth below it, is no point of the body's.
#[test]
fn two_placements_of_a_part_are_read_on_that_part() {
    let mut doc = design(vec![ball(), side_cut()]);
    let part = doc.add_component(Some("part"), 0).unwrap();
    for f in &mut doc.features {
        f.component = part;
    }
    let far = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let [p, q] = [300.0, 600.0].map(|x| doc.add_occurrence(part, 0, far(x)).unwrap());
    let opened = open(&joined(&doc, origin(p, "F1:side~2", SOUTH), origin(q, "F1:side~2", NORTH)));
    let joint = &opened.assembly.joints[0];
    assert_eq!(joint.a.snap.face_names(), ["F1:side~1"]);
    assert_eq!(joint.b.snap.face_names(), ["F1:side~2"]);
    // On the design itself, which has no such body, neither is found.
    let opened = open(&joined(&doc, origin(0, "F1:side~2", SOUTH), origin(q, "F1:side~2", [300.0, 0.0, 0.0])));
    let joint = &opened.assembly.joints[0];
    assert_eq!(joint.a.snap.face_names(), ["?????F1:side~2"]);
    assert_eq!(joint.b.snap.face_names(), ["??F1:side~2"]);
    let mut v = json!({"type": "edge", "path": [p], "at": NORTH, "name": "F1:side~2", "edge": {"type": "edge", "at": NORTH, "name": "F1:side~2"}});
    let mut seen = 0;
    visit(&mut v, Around::default(), &mut |s| {
        assert!(s.at.is_none());
        seen += 1;
    });
    assert_eq!(seen, 2);
}

/// A design whose record does not read as the step finds it: every number is left waiting, none
/// taken for today's.
#[test]
fn a_design_that_cannot_be_read_leaves_its_numbers_waiting() {
    let mut doc = design(vec![ball(), side_cut()]);
    round(&mut doc, "F1:side~3", NORTH);
    let mut v = joined(&doc, origin(0, "F1:side~3", NORTH), origin(0, "F1:side", NORTH));
    v["features"][0]["id"] = json!("not a number");
    let drawing = measured(&design(vec![ball(), side_cut()]), &["F1:side~3"]);
    let text = v.to_string();
    let (now, drawings, said) = with_drawings(vec![drawing], || follow(&text, &[Numbering::Today, Numbering::ExactWithPoles])).unwrap();
    let warnings = said.warnings;
    let v: Value = serde_json::from_str(&now.unwrap()).unwrap();
    assert_eq!(v["features"][2]["edge_names"], json!(["?????F1:side~3"]));
    let joint = &v["assembly"]["joints"][0];
    assert_eq!((&joint["a"]["snap"]["edge"], &joint["b"]["snap"]["edge"]), (&json!("?????F1:side~3"), &json!("F1:side")));
    doc.drawings.push(Arc::new(drawings.into_iter().next().unwrap()));
    assert_eq!(dimensioned(&doc), ["?????F1:side~3"]);
    assert!(warnings.len() == 1 && warnings[0].starts_with("4 saved"), "{warnings:?}");
}

/// A drawing a newer build saved keeps all it holds when one of its dimensions is renumbered:
/// the records this build cannot read, the ids they use, and what reading it had to say.
#[test]
fn a_renumbered_drawing_of_a_newer_build_loses_nothing() {
    let doc = design(vec![ball(), side_cut()]);
    let d = measured(&doc, &["F1:side~3"]);
    let mut drawing: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    let format = drawing["format"].as_str().unwrap().to_string();
    let (prefix, number) = format.rsplit_once('/').unwrap();
    drawing["format"] = json!(format!("{prefix}/{}", number.parse::<u32>().unwrap() + 1));
    let kept = crate::ids::encode(77);
    let future = json!([{"id": kept, "edge": "F1:side~3"}]);
    drawing["future_views"] = future.clone();
    let mut unread = drawing["dimensions"][0].clone();
    unread["id"] = json!(crate::ids::encode(78));
    unread["future_style"] = json!({"wavy": true});
    drawing["dimensions"].as_array_mut().unwrap().push(unread.clone());
    let mut file = saved(&doc, By::Poles);
    file["drawings"] = json!([drawing]);
    let opened = open(&file);
    let saved_again: Value = serde_json::from_str(&opened.to_json()).unwrap();
    let again = open(&saved_again);
    for doc in [&opened, &again] {
        assert_eq!(dimensioned(doc), ["F1:side~2"]);
        assert!(height(doc, "F1:side~2", Vec3::new(NOWHERE[0], NOWHERE[1], NOWHERE[2])) > 0.0);
        let newer = doc.drawings[0].newer_file.as_ref().expect("still a newer build's");
        assert_eq!(newer.not_understood.len(), 2, "{:?}", newer.not_understood);
        let v: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let v = &v["drawings"][0];
        assert_eq!((&v["format"], &v["future_views"]), (&drawing["format"], &future));
        assert!(v["dimensions"].as_array().unwrap().contains(&unread), "{}", v["dimensions"]);
        // Their ids are still taken: an object given one is refused.
        let mut clash = (*doc.drawings[0]).clone();
        clash.each_reference_mut(&mut |_| {});
        Arc::make_mut(&mut clash.dimensions[0]).id = 77;
        assert!(clash.to_json().is_err());
    }
    assert!(opened.load_warnings.iter().any(|w| w.contains("newer SolidCraft")), "{:?}", opened.load_warnings);
}

/// What opening a design took to repair in its drawings is said when a dimension of the same
/// drawing is renumbered too.
#[test]
fn a_renumbered_drawing_keeps_its_own_warnings() {
    let doc = design(vec![ball(), side_cut()]);
    let mut d = measured(&doc, &["F1:side~3"]);
    d.load_warnings.push("Sheet 1 sketch: repaired".into());
    let text = saved(&doc, By::Poles).to_string();
    let (_, drawings, _) = with_drawings(vec![d], || follow(&text, &[Numbering::Today, Numbering::ExactWithPoles])).unwrap();
    assert_eq!(drawings[0].load_warnings, ["Sheet 1 sketch: repaired"]);
}

/// The side-cut ball with `n` pockets in its flat face, each with a rounded corner whose edge name
/// holds a number: two features a pocket, every second one asking for the model before it.
fn long_history(n: usize) -> Document {
    let mut doc = design(vec![ball(), side_cut()]);
    for k in 0..n {
        let (y, z) = (-28.0 + 5.0 * (k % 12) as f64, -28.0 + 5.0 * (k / 12) as f64);
        doc.add_feature(kind(json!({"type": "box", "corner": [17.0, y, z], "length": "10", "width": "3", "height": "3", "operation": "cut"})), None)
            .unwrap();
        let id = doc.features.last().unwrap().id;
        round(&mut doc, &format!("F{id}:+y|F{id}:+z~2"), [18.5, y + 3.0, z + 3.0]);
        if let crate::FeatureKind::Fillet { radius, .. } = &mut doc.features.last_mut().unwrap().kind {
            *radius = "0.5".into();
        }
    }
    doc
}

/// Opening a long history that holds a number in every second feature builds each feature once,
/// the design's own evaluation included.
#[test]
fn a_long_history_is_built_once_as_it_opens() {
    let doc = long_history(12);
    let built = crate::features_built_here();
    let opened = open(&saved(&doc, By::Poles));
    let mut model = Model::new();
    model.evaluate(&opened);
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(crate::features_built_here() - built, doc.features.len());
}

/// What opening `file` with its saved model `cache` builds, and the milliseconds the read and the
/// model took.
fn open_cached(file: &Value, cache: Option<&crate::SavedModel>) -> (Document, Model, usize, [f64; 2]) {
    let text = file.to_string();
    let (built, start) = (crate::features_built_here(), std::time::Instant::now());
    let doc = Document::from_json(&text).unwrap();
    let read = start.elapsed().as_secs_f64() * 1e3;
    let model = cache.and_then(|cache| Model::adopt(&doc, cache).ok()).unwrap_or_else(|| {
        let mut model = Model::new();
        model.evaluate(&doc);
        model
    });
    let all = start.elapsed().as_secs_f64() * 1e3;
    (doc, model, crate::features_built_here() - built, [read, all - read])
}

/// The builds and times of opening a design of `n` pockets by its saved model: the first time,
/// again without a save, after a save, and a design that holds no number.
fn opening_costs(n: usize) -> [(usize, [f64; 2]); 4] {
    let plain = |doc: &Document| {
        let mut doc = doc.clone();
        for f in &mut doc.features {
            f.edge_names.clear();
        }
        doc
    };
    let cached = |doc: &Document| {
        let mut model = Model::new();
        model.evaluate(doc);
        model.saved(doc).unwrap()
    };
    let doc = long_history(n);
    let (file, cache) = (saved(&doc, By::Poles), cached(&doc));
    let (_, _, first, t1) = open_cached(&file, Some(&cache));
    let (opened, model, again, t2) = open_cached(&file, Some(&cache));
    let (kept, resaved) = (model.saved(&opened).unwrap(), serde_json::from_str(&opened.to_json()).unwrap());
    let (_, _, after, t3) = open_cached(&resaved, Some(&kept));
    let control = plain(&doc);
    let (_, _, none, t4) = open_cached(&saved(&control, By::Poles), Some(&cached(&control)));
    [(first, t1), (again, t2), (after, t3), (none, t4)]
}

/// A design with a saved model that holds a number is built once each time it opens until it is
/// saved; saved, and when it holds none, it opens by its model.
#[test]
fn a_design_opens_by_its_saved_model_once_it_is_saved() {
    let n = long_history(4).features.len();
    assert_eq!(opening_costs(4).map(|(built, _)| built), [n, n, 0, 0]);
}

#[test]
#[ignore = "prints times"]
fn opening_times() {
    for n in [12, 48, 96] {
        eprintln!("COST {} features (first cached open, unsaved reopen, after save, no number): {:?}", 2 * n + 2, opening_costs(n));
    }
}

fn cylinder(base: [f64; 3], radius: &str, operation: &str) -> Value {
    json!({"type": "cylinder", "base": base, "axis": [0.0, 0.0, 1.0], "radius": radius, "height": "10", "operation": operation})
}

/// A box through the cylinder of radius 10 at the origin that cuts from `corner`.
fn cut_through(corner: [f64; 3], length: &str) -> Value {
    json!({"type": "box", "corner": corner, "length": length, "width": "40", "height": "20", "operation": "cut"})
}

/// `doc` with a `blend` ("fillet" or "chamfer") of the edges `picks`, each its name and its point.
fn blended(mut doc: Document, blend: &str, picks: &[(&str, [f64; 3])]) -> Document {
    let size = if blend == "fillet" { "radius" } else { "distance" };
    let mut record = json!({"type": blend, "edges": picks.iter().map(|p| p.1).collect::<Vec<_>>()});
    record[size] = json!("1");
    doc.add_feature(kind(record), None).unwrap();
    doc.features.last_mut().unwrap().edge_names = picks.iter().map(|p| p.0.to_string()).collect();
    doc
}

/// Faces a release may have named on a cylinder `F1`, its seam's and a cut's pieces both, and on a
/// boss `F2` on a block: more than any one release body had, for the other limits to be what decides.
const PIECES: [&str; 13] = [
    "F1:side",
    "F1:side#1",
    "F1:side#2",
    "F1:side#7",
    "F1:side#[F1:top]",
    "F1:side#[F2:+x]",
    "F1:side#[F2:-x]",
    "F1:top",
    "F2:-y",
    "F1:+z",
    "F2:side",
    "F2:side#1",
    "F2:side#2",
];

/// The model a release keeps beside the design `file`: one body, on which each feature found `faces`.
fn release_model(file: &Value, faces: &[&str]) -> Value {
    let ids = file["features"].as_array().unwrap().iter().map(|f| json!({"id": f["id"], "skipped": false, "state": 0}));
    json!({
        "features": ids.collect::<Vec<_>>(),
        "states": [{"bodies": [[0, 1]]}],
        "model_bodies": [{"name": "Body1", "names": 0}],
        "names": [{"faces": faces}],
    })
}

/// `file` opened with the `model` its release kept.
fn open_with(file: &Value, model: Value) -> Document {
    let model = std::sync::Arc::new(crate::saved_pieces::SavedPieces::read(model).expect("a model is read"));
    let parts = crate::render_resources::ContainerParts { saved_pieces: Some(model), ..Default::default() };
    crate::render_resources::with_container_parts(parts, || open(file)).0
}

/// `file` opened with a release's model whose body had `faces`.
fn open_release(file: &Value, faces: &[&str]) -> Document {
    open_with(file, release_model(file, faces))
}

fn reopened(doc: &Document) -> Document {
    open(&serde_json::from_str(&doc.to_json()).unwrap())
}

/// A fillet of variable radius, or of a spline of radii, on the two pieces of a closed rim had each
/// piece by itself on solidcore, also with the tangent chain on: neither goes to the whole rim, and
/// nor does a pick beside it.
#[test]
fn a_law_along_a_piece_is_asked_for_again() {
    let (foot, across) = ([20.0, 1.0, 10.0], [20.0, 9.0, 10.0]);
    for style in [
        json!({"type": "variable", "radius2": "1", "start": foot, "mid": [[0.5, "2"]]}),
        json!({"type": "spline", "start": foot, "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], "radii": ["2", "1"]}),
    ] {
        let boss = design(vec![block(0.0, "40", "new_body"), cylinder([20.0, 5.0, 10.0], "4", "join")]);
        let mut file = saved(&blended(boss, "fillet", &[("F1:+z|F2:side#1", foot), ("F1:+z|F2:side", across)]), By::Release);
        file["features"][2]["style"] = style.clone();
        let mut opened = open_release(&file, &PIECES);
        for _ in 0..2 {
            assert_eq!(opened.features[2].edge_names, ["??F1:+z|F2:side#1", "F1:+z|F2:side"], "{style}");
            opened = reopened(&opened);
        }
    }
    // Beside a piece that is asked for, a pick of the wall's own name is left as it is.
    let flat = design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut_through([-20.0, 6.0, -5.0], "40")]);
    let picks = [("F1:side#2|F2:-y", [0.0, -10.0, 5.0]), ("F1:side|F2:-y", [8.0, 6.0, 2.0])];
    let opened = open_release(&saved(&blended(flat, "fillet", &picks), By::Release), &PIECES);
    assert_eq!(opened.features[2].edge_names, ["??F1:side#2|F2:-y", "F1:side|F2:-y"]);
}

/// Half of a cylinder of radius 10 and height 10 (x > 0), whose round wall solidcore had in two
/// pieces, south and north. Its top edge runs from (0, -10, 10) to (0, 10, 10).
fn half_cylinder() -> Document {
    design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut_through([-20.0, -20.0, -5.0], "20")])
}

const HALF: [&str; 5] = ["F1:side#1", "F1:side#2", "F1:top", "F1:bottom", "F2:+x"];
const SOUTH_ARC: (&str, [f64; 3]) = ("F1:side#1|F1:top", [6.0, -8.0, 10.0]);
const NORTH_ARC: (&str, [f64; 3]) = ("F1:side#2|F1:top", [6.0, 8.0, 10.0]);
const SOUTH_END: [f64; 3] = [0.0, -10.0, 10.0];
const NORTH_END: [f64; 3] = [0.0, 10.0, 10.0];

/// `doc` as a release saved it, with a fillet of `picks` whose radius is `radii` at the end nearest
/// `start`, halfway, and at the other end.
fn law_along(doc: Document, picks: &[(&str, [f64; 3])], radii: [&str; 3], start: [f64; 3]) -> Value {
    let mut file = saved(&blended(doc, "fillet", picks), By::Release);
    let round = file["features"].as_array_mut().unwrap().last_mut().unwrap();
    round["radius"] = json!(radii[0]);
    round["style"] = json!({"type": "variable", "radius2": radii[2], "start": start, "mid": [[0.5, radii[1]]]});
    round["edge_refs"] = picks.iter().map(|_| json!({"dir": [0.0, 0.0, 0.0], "min": [0.0, -10.0, 0.0], "max": [10.0, 10.0, 10.0]})).collect();
    file
}

/// The volume of the design's one body, which passes the kernel's full check, and whether it has a
/// corner at each point.
fn built(doc: &Document, corners: &[[f64; 3]]) -> (f64, Vec<bool>) {
    let mut model = Model::new();
    model.evaluate(doc);
    let made = model.results.last().unwrap();
    assert!(made.error.is_none() && made.warning.is_none(), "{:?} {:?}", made.error, made.warning);
    let body = &model.state().bodies[0].body;
    let check = solidcraft_kernel::validity(body);
    assert!(check.ok(), "{:?}", check.check);
    let points: Vec<Vec3> = (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).collect();
    let at = |c: &[f64; 3]| points.iter().any(|p| p.dist(Vec3::new(c[0], c[1], c[2])) < 1e-6);
    (solidcraft_kernel::measure(body).unwrap().volume, corners.iter().map(at).collect())
}

/// A round whose radius varies along an edge that solidcore had in two pieces, both picked, is on
/// the whole edge, picked once: the law ran once along both from the end at its start (decision
/// 151). The body is that of a round of the one edge drawn today, in whichever order the pieces were
/// picked, and one picked twice counts once. The radius r at an end of the edge leaves the wall's
/// upright there at z = 10 - r, so the law runs from the end it was saved to start at.
#[test]
fn a_law_along_every_piece_of_an_edge_is_on_the_whole_edge() {
    const WHOLE: &str = "F1:side|F1:top";
    let (forth, back) = (vec![SOUTH_ARC, NORTH_ARC], vec![NORTH_ARC, SOUTH_ARC]);
    let twice = vec![SOUTH_ARC, NORTH_ARC, SOUTH_ARC];
    let corners = |south: f64, north: f64| [[0.0, -10.0, 10.0 - south], [0.0, 10.0, 10.0 - north]];
    for (radii, start, ends) in [
        (["2", "3", "2"], SOUTH_END, corners(2.0, 2.0)),
        (["2", "3", "4"], SOUTH_END, corners(2.0, 4.0)),
        (["2", "3", "4"], NORTH_END, corners(4.0, 2.0)),
    ] {
        let twin = open(&law_along(half_cylinder(), &[(WHOLE, [10.0, 0.0, 10.0])], radii, start));
        let (volume, there) = built(&twin, &ends);
        assert_eq!(there, [true, true], "{radii:?} from {start:?}: the twin's ends");
        // 0.68.0 made this body of 2-3-2 with 1530.607 mm³, its round a little off the law.
        assert!(radii[2] != "2" || (volume - 1530.607).abs() < 0.02, "{volume}");
        for picks in [&forth, &back, &twice] {
            let what = format!("{radii:?} from {start:?}, picked {picks:?}");
            let mut opened = open_release(&law_along(half_cylinder(), picks, radii, start), &HALF);
            for turn in ["opened", "saved and opened again"] {
                let f = opened.features.last().unwrap();
                assert_eq!((f.edge_names.as_slice(), f.edge_refs.len()), ([WHOLE.to_string()].as_slice(), 1), "{what}, {turn}");
                let crate::FeatureKind::Fillet { edges, .. } = &f.kind else { panic!("{what}: a fillet") };
                assert_eq!(edges.len(), 1, "{what}, {turn}");
                assert!(opened.load_warnings.is_empty(), "{what}, {turn}: {:?}", opened.load_warnings);
                let (now, there) = built(&opened, &ends);
                assert!((now - volume).abs() < 1e-9 * volume, "{what}, {turn}: {now}, drawn today {volume}");
                assert_eq!(there, [true, true], "{what}, {turn}");
                let text = opened.to_json();
                opened = reopened(&opened);
                assert_eq!(opened.to_json(), text, "{what}, {turn}");
            }
        }
    }
}

/// Such a round asks for its edges again where the whole edge may not have the law as it was saved:
/// a piece not picked; a start between the ends; each piece by itself, the chain switch off; another
/// edge beside them; two edges under one law; a rim that closes, whose start does not tell the
/// direction; an edge that others continue; both walls in pieces; edges the
/// release told apart by their place among those of two faces; and a design without its release's model.
#[test]
fn a_law_that_may_run_otherwise_along_the_whole_edge_is_asked_for_again() {
    let both = [SOUTH_ARC, NORTH_ARC];
    let half = |picks: &[(&str, [f64; 3])], start: [f64; 3]| law_along(half_cylinder(), picks, ["2", "3", "4"], start);
    let mut alone = half(&both, SOUTH_END);
    alone["features"][2]["tangent_chain"] = json!(false);
    let foot = [("F1:side#1|F1:bottom", [6.0, -8.0, 0.0]), ("F1:side#2|F1:bottom", [6.0, 8.0, 0.0])];
    let rim = |radii| {
        let picks = [("F1:side#1|F1:top", [0.0, -10.0, 10.0]), ("F1:side#2|F1:top", [0.0, 10.0, 10.0])];
        law_along(design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body")]), &picks, radii, [10.0, 0.0, 10.0])
    };
    // The top in two pieces too, along the same seam.
    let parted = [("F1:side#1|F1:top#1", SOUTH_ARC.1), ("F1:side#2|F1:top#2", NORTH_ARC.1)];
    let both_walls = ["F1:side#1", "F1:side#2", "F1:top#1", "F1:top#2", "F1:bottom", "F2:+x"];
    let tied = [("F1:side#1|F1:top~1", SOUTH_ARC.1), ("F1:side#1|F1:top~2", NORTH_ARC.1)];
    let each = [("F1:side#1|F1:top~1", SOUTH_ARC.1), ("F1:side#2|F1:top~2", NORTH_ARC.1)];
    let three: Vec<&str> = HALF.into_iter().chain(["F1:side#3"]).collect();
    let mut wrong = Vec::new();
    for (what, file, faces) in [
        ("one piece", half(&[SOUTH_ARC], SOUTH_END), &HALF[..]),
        ("one piece twice", half(&[NORTH_ARC, NORTH_ARC], SOUTH_END), &HALF),
        ("a third piece", half(&both, SOUTH_END), &three),
        ("from the middle", half(&both, [10.0, 0.0, 10.0]), &HALF),
        ("from off the edge", half(&both, [0.0, -10.0, 5.0]), &HALF),
        ("each piece alone", alone, &HALF),
        ("another edge too", half(&[SOUTH_ARC, NORTH_ARC, ("F1:top|F2:+x", [0.0, 0.0, 10.0])], SOUTH_END), &HALF),
        ("two edges", half(&[both, foot].concat(), SOUTH_END), &HALF),
        ("a closed rim", rim(["2", "3", "4"]), &HALF),
        ("a closed rim, the other way", rim(["4", "3", "2"]), &HALF),
        ("both walls in pieces", half(&parted, SOUTH_END), &both_walls),
        ("told by their place", half(&tied, SOUTH_END), &HALF),
        ("each piece told by its place too", half(&each, SOUTH_END), &HALF),
        ("no model", half(&both, SOUTH_END), &[]),
    ] {
        let names = file["features"].as_array().unwrap().last().unwrap()["edge_names"].as_array().unwrap().clone();
        let marked = |n: &Value| n.as_str().map(|n| if n.contains('#') { format!("??{n}") } else { n.to_string() }).unwrap();
        let want: Vec<String> = names.iter().map(marked).collect();
        let mut opened = if faces.is_empty() { open(&file) } else { open_release(&file, faces) };
        for turn in ["opened", "saved and opened again"] {
            let f = opened.features.last().unwrap();
            if f.edge_names != want || f.edge_refs.len() != want.len() {
                wrong.push(format!("{what}, {turn}: {:?}", f.edge_names));
            }
            opened = reopened(&opened);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // The arc round the end of a slab, which the slab's sides continue: at one radius it is the whole
    // arc, but a law may have run on along the sides.
    let slab = || {
        let flat = json!({"type": "box", "corner": [-20.0, -10.0, 0.0], "length": "20", "width": "20", "height": "10", "operation": "join"});
        design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), flat])
    };
    let file = law_along(slab(), &both, ["2", "3", "2"], SOUTH_END);
    assert_eq!(open_release(&file, &HALF).features[2].edge_names, both.map(|(n, _)| format!("??{n}")));
    let mut constant = file.clone();
    constant["features"][2]["style"] = json!({"type": "constant"});
    assert_eq!(open_release(&constant, &HALF).features[2].edge_names, ["F1:side|F1:top"; 2]);
}

/// The slot that leaves the wall in two pieces fails to build: its body has the wall whole, which
/// says nothing of the piece picked. The pick waits, also beside others and once saved again, and is
/// on its piece when the slot is repaired.
#[test]
fn a_piece_behind_a_failing_cut_waits_for_it() {
    let doc = design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut_through([-2.0, -20.0, -5.0], "4")]);
    let rim = [10.0, 0.0, 10.0];
    let mut file = saved(&blended(doc, "fillet", &[("F1:side#1|F1:top", rim), ("F1:side|F1:top", rim)]), By::Release);
    file["features"][1]["length"] = json!("no_such_parameter");
    let mut opened = open_release(&file, &PIECES);
    for _ in 0..2 {
        assert_eq!(opened.features[2].edge_names, ["???F1:side#1|F1:top", "F1:side|F1:top"]);
        opened = reopened(&opened);
    }
    let mut file: Value = serde_json::from_str(&opened.to_json()).unwrap();
    file["features"][1]["length"] = json!("4");
    assert_eq!(last_name(&open(&file)), "F1:side#[F2:+x]|F1:top#[F2:+x]");
}

/// The slot was changed since into a pocket from below that reaches neither the rim nor the wall. No
/// feature is gone, but the release's own model had the wall whole there: the piece was the slot's.
#[test]
fn a_piece_of_a_cut_changed_since_is_asked_for_again() {
    let rim = [10.0, 0.0, 10.0];
    let pocket = json!({"type": "box", "corner": [-2.0, -2.0, -1.0], "length": "4", "width": "4", "height": "3", "operation": "cut"});
    let doc = design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), pocket]);
    let file = saved(&blended(doc, "fillet", &[("F1:side#1|F1:top", rim)]), By::Release);
    let mut opened = open_release(&file, &["F1:side", "F1:top", "F1:bottom", "F2:+x", "F2:-x", "F2:+y", "F2:-y", "F2:+z"]);
    for _ in 0..2 {
        assert_eq!(last_name(&opened), "??F1:side#1|F1:top");
        opened = reopened(&opened);
    }
}

/// The release's model has the piece on the body before the round, but not that the round had it: the
/// round was suppressed, or after the history marker, or ran with a warning, as when one of two
/// picks was lost and the other built. The pick is asked for again, the one of the wall's own name
/// beside it left as it is; the same model of a round that ran clean widens both, and so does one
/// whose whole warning is that its radius was reduced to fit.
#[test]
fn a_piece_is_widened_only_where_the_release_made_the_round_without_a_word() {
    let flat = design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut_through([-20.0, 6.0, -5.0], "40")]);
    let picks = [("F1:side#2|F2:-y", [8.0, 6.0, 5.0]), ("F1:side|F2:-y", [8.0, 6.0, 2.0])];
    let file = saved(&blended(flat, "fillet", &picks), By::Release);
    let with = |step: usize, key: &str, value: Value| {
        let mut model = release_model(&file, &PIECES);
        model["features"][step][key] = value;
        model
    };
    let lost = "1 edge is no longer there and was left out";
    let reduced = "the radius is reduced to 0.999 mm, the largest that fits these edges";
    let some_reduced = "the radius is reduced to 0.5, 1.707 mm on 2 of 4 edges, the largest that fits them";
    let mut wrong = Vec::new();
    for (what, model, asks) in [
        ("made", release_model(&file, &PIECES), false),
        ("the round skipped", with(2, "skipped", json!(true)), true),
        ("the round without a word of having run", with(2, "skipped", Value::Null), true),
        ("the step before skipped", with(1, "skipped", json!(true)), true),
        ("a pick lost", with(2, "warning", json!(lost)), true),
        ("reduced to fit", with(2, "warning", json!(reduced)), false),
        ("some reduced to fit", with(2, "warning", json!(some_reduced)), false),
        ("a pick lost, then reduced", with(2, "warning", json!(format!("{lost}; {reduced}"))), true),
        ("reduced, then a pick lost", with(2, "warning", json!(format!("{reduced}; {lost}"))), true),
        ("some reduced, then a pick lost", with(2, "warning", json!(format!("{some_reduced}; {lost}"))), true),
        ("a warning of a newer kind", with(2, "warning", json!({"key": "blend.lost"})), true),
        ("the round failed", with(2, "errored", json!(true)), true),
    ] {
        let mut opened = open_with(&file, model);
        for turn in ["opened", "saved and opened again"] {
            let names = &opened.features[2].edge_names;
            let whole = names.iter().all(|n| n.starts_with("F1:side|F2:-y~")) && names[0] == names[1];
            if if asks { names != &["??F1:side#2|F2:-y", "F1:side|F2:-y"] } else { !whole } {
                wrong.push(format!("{what}, {turn}: {names:?}"));
            }
            opened = reopened(&opened);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A piece left waiting has no evidence when it is looked for again, the release's model being
/// gone with its file: one of a format whose pieces main asks for, or of any, is then not widened.
#[test]
fn a_piece_that_waited_is_not_widened_later() {
    let foot = [20.0, 1.0, 10.0];
    let far = json!({"type": "box", "corner": [0.0, 0.0, -1.0], "length": "no_such_parameter", "width": "2", "height": "2", "operation": "cut"});
    let doc = design(vec![block(0.0, "40", "new_body"), cylinder([20.0, 5.0, 10.0], "4", "join"), far]);
    for old in [true, false] {
        let mut file = saved(&blended(doc.clone(), "fillet", &[("F1:+z|F2:side#1", foot)]), By::Release);
        if old {
            file["format"] = json!(crate::format::format_string(LAST_BEFORE_WHOLE_TAPERS));
            file.as_object_mut().unwrap().remove("format_pending");
        }
        let mut opened = open_release(&file, &PIECES);
        for _ in 0..2 {
            assert_eq!(last_name(&opened), "???F1:+z|F2:side#1", "old {old}");
            opened = reopened(&opened);
        }
        let mut file: Value = serde_json::from_str(&opened.to_json()).unwrap();
        file["features"][2]["length"] = json!("2");
        let mut opened = open(&file);
        for _ in 0..2 {
            assert_eq!(last_name(&opened), "??F1:+z|F2:side#1", "old {old}");
            opened = reopened(&opened);
        }
    }
}

/// Releases on solidcore cut a round wall at its seam, and the edges across it too; scx has both
/// whole. A round or chamfer saved on such a piece is on the whole edge, which its tangent chain
/// ran over all of on solidcore (decision 151): the foot of a boss, one of the two edges a flat cuts
/// a disc in, and that edge again under the wall's own name, which solidcore gave to another
/// piece. The design says nothing, and stays so when it is saved and opened again.
#[test]
fn a_blend_on_a_piece_solidcore_cut_at_a_seam_is_on_the_whole_edge() {
    let boss = design(vec![block(0.0, "40", "new_body"), cylinder([20.0, 5.0, 10.0], "4", "join")]);
    // The flat y = 6 cuts the disc of radius 10 at x = -8 and 8.
    let disc = design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut_through([-20.0, 6.0, -5.0], "40")]);
    let named = |doc: &Document, at: [f64; 3]| {
        let body = only_body(doc);
        let i = (0..body.body.edge_count()).find(|i| crate::name_lookup::pick_on_edge(&body, *i, Vec3::new(at[0], at[1], at[2])) == Some(true));
        edge_names(&body)[i.unwrap()].clone()
    };
    let (foot, right) = ([20.0, 1.0, 10.0], [8.0, 6.0, 5.0]);
    let whole = named(&disc, right);
    assert!(whole.starts_with("F1:side|F2:-y~"), "{whole}");
    let cases: Vec<(&Document, Vec<(&str, [f64; 3])>, &str)> = vec![
        (&boss, vec![("F1:+z|F2:side#1", foot)], "F1:+z|F2:side"),
        (&disc, vec![("F1:side#2|F2:-y", right), ("F1:side|F2:-y", [8.0, 6.0, 2.0])], &whole),
        (&disc, vec![("F1:side#[F1:top]|F2:-y~2", right), ("F1:side|F2:-y", [8.0, 6.0, 2.0])], &whole),
    ];
    for blend in ["fillet", "chamfer"] {
        for (part, picks, want) in &cases {
            let what = format!("{blend} on {picks:?}");
            let mut opened = open_release(&saved(&blended((*part).clone(), blend, picks), By::Release), &PIECES);
            for turn in ["opened", "saved and opened again"] {
                assert!(opened.features.last().unwrap().edge_names.iter().all(|n| n == want), "{what}, {turn}: {:?}", opened.features.last());
                assert!(opened.load_warnings.is_empty(), "{what}, {turn}: {:?}", opened.load_warnings);
                let text = opened.to_json();
                opened = open(&serde_json::from_str(&text).unwrap());
                assert_eq!(opened.to_json(), text, "{what}, {turn}");
            }
            let mut model = Model::new();
            model.evaluate(&opened);
            let made = model.results.last().unwrap();
            assert!(made.error.is_none(), "{what}: {:?}", made.error);
            assert!(only_body(&opened).body.validity().is_empty(), "{what}");
        }
    }
}

/// Such a piece is asked for again where the whole edge may not be what was rounded: the picked
/// edge alone; a point on no such edge, or near two; a wall in pieces today, off the point; a piece that
/// a feature cut, deleted or suppressed since; and a design scx saved, whose pieces were its own.
#[test]
fn a_piece_that_may_not_be_a_seams_is_asked_for_again() {
    const WHOLE_RIM: &str = "F1:side|F1:top";
    let disc = |cut: Value| design(vec![cylinder([0.0, 0.0, 0.0], "10", "new_body"), cut]);
    let flat = || disc(cut_through([-20.0, 6.0, -5.0], "40"));
    // A slot through the middle, which leaves the wall and its rims in two pieces.
    let slot = || disc(cut_through([-2.0, -20.0, -5.0], "4"));
    let (right, rim) = ([8.0, 6.0, 5.0], [10.0, 0.0, 10.0]);
    let without_slot = |name: &str| {
        let mut doc = blended(slot(), "fillet", &[(name, rim)]);
        doc.features.remove(1);
        doc
    };
    let mut alone = saved(&blended(flat(), "fillet", &[("F1:side#2|F2:-y", right)]), By::Release);
    alone["features"][2]["tangent_chain"] = json!(false);
    // The flat y = 9.99998 cuts the disc at x = -0.02 and 0.02, both within a pick's reach of the middle.
    let two = disc(cut_through([-20.0, 9.999_98, -5.0], "40"));
    let release = |doc: Document| saved(&doc, By::Release);
    let cases = [
        ("the picked edge alone", alone, "F1:side#2|F2:-y"),
        ("a point on no such edge", release(blended(flat(), "fillet", &[("F1:side#2|F2:-y", [0.0, -10.0, 5.0])])), "F1:side#2|F2:-y"),
        ("two edges at the point", release(blended(two, "fillet", &[("F1:side#2|F2:-y", [0.0, 10.0, 5.0])])), "F1:side#2|F2:-y"),
        ("cut by a feature deleted since", release(without_slot("F1:side#1|F1:top")), "F1:side#1|F1:top"),
        ("saved on scx", saved(&blended(flat(), "fillet", &[("F1:side#2|F2:-y", right)]), By::EarlyScx), "F1:side#2|F2:-y"),
    ];
    for (what, file, name) in cases {
        let opened = open_release(&file, &PIECES);
        assert_eq!(last_name(&opened), format!("??{name}"), "{what}");
        assert!(opened.load_warnings.iter().any(|w| w.contains(name) && w.contains("pick it again")), "{what}: {:?}", opened.load_warnings);
    }
    // Told by a feature deleted since, not by a number: a name of today's kind, left to the lookup.
    assert_eq!(last_name(&open_release(&release(without_slot("F1:side#[F2:+x]|F1:top")), &PIECES)), "F1:side#[F2:+x]|F1:top");
    // A wall in two pieces today: the piece the point is on, as for any name whose number is gone.
    let opened = open_release(&release(blended(slot(), "fillet", &[("F1:side#7|F1:top", rim)])), &PIECES);
    assert_eq!(last_name(&opened), "F1:side#[F2:+x]|F1:top#[F2:+x]");
    let opened = open_release(&release(blended(slot(), "fillet", &[("F1:side#7|F1:top", [0.0, 0.0, 10.0])])), &PIECES);
    assert_eq!(last_name(&opened), "??F1:side#7|F1:top", "on neither piece");
    // Suppressed, the slot is there to be read, and the piece keeps a name that is not the whole rim's.
    for name in ["F1:side#1|F1:top", "F1:side#7|F1:top"] {
        let mut doc = blended(slot(), "fillet", &[(name, rim)]);
        doc.features[1].suppressed = true;
        assert_ne!(last_name(&open_release(&release(doc), &PIECES)), WHOLE_RIM, "{name}");
    }
}

/// A spring of a square section 2 wide and high about radius 10, one turn of pitch 8.
fn spring() -> Value {
    json!({"type": "coil", "base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "diameter": "20", "pitch": "8", "turns": "1", "section": "square",
        "section_size": "2", "operation": "new_body"})
}

/// The point of the spring's section at (`r`, `z`) from its middle at the start, `turn` of a turn on.
fn on_spring(r: f64, z: f64, turn: f64) -> [f64; 3] {
    let angle = turn * std::f64::consts::TAU;
    [r * angle.det_cos(), r * angle.det_sin(), z + 8.0 * turn]
}

/// `name`, picked at `at` for an offset of the spring's faces, as opened from a file `by` saved:
/// its name, and whether the design asks for the pick again.
fn spring_face(name: &str, at: [f64; 3], by: By) -> (String, bool) {
    let mut doc = design(vec![spring()]);
    doc.add_feature(kind(json!({"type": "offset_face", "faces": [at], "distance": "1"})), Some("Move")).unwrap();
    let mut file = saved(&doc, by);
    file["features"][1]["face_names"] = json!([name]);
    let opened = open(&file);
    let back: Value = serde_json::from_str(&opened.to_json()).unwrap();
    let asks = opened.load_warnings.iter().any(|w| w.starts_with("Move") && w.contains(name) && w.contains("pick it again"));
    assert_eq!(opened.load_warnings.is_empty(), !asks, "{:?}", opened.load_warnings);
    (back["features"][1]["face_names"][0].as_str().unwrap().to_string(), asks)
}

/// solidcore made a coil's faces in another order and more pieces than scx, so its `F1:face:4` was
/// the outer wall of a spring that has only four walls and two ends here. The saved point says
/// which face it was, whatever its place says, without a word; one on no face, on the edge of two
/// or on none at all asks for the pick again. A design saved on scx has today's places.
#[test]
fn a_coils_face_saved_by_its_place_on_solidcore_is_the_one_under_its_point() {
    let outer = on_spring(11.0, 0.3, 0.2);
    let mut model = Model::new();
    model.evaluate(&design(vec![spring()]));
    let body = model.state().bodies[0].clone();
    let names = face_names(&body);
    let at = |p: [f64; 3]| {
        let found = crate::name_lookup::faces_at_saved_point(&body, Vec3::new(p[0], p[1], p[2]));
        assert_eq!(found.len(), 1, "{p:?}");
        names[found[0].0].clone()
    };
    let walls = [
        outer,
        on_spring(9.0, 0.3, 0.7),
        on_spring(10.2, 1.0, 0.4),
        on_spring(10.2, -1.0, 0.9),
        on_spring(10.2, 0.3, 0.0),
        on_spring(10.2, 0.3, 1.0),
    ];
    assert_eq!(walls.iter().map(|p| at(*p)).collect::<BTreeSet<_>>().len(), 6, "each on a face of its own");
    for (i, p) in walls.into_iter().enumerate() {
        for place in 0..10 {
            let name = format!("F1:face:{place}");
            assert_eq!(spring_face(&name, p, By::Release), (at(p), false), "wall {i} as {name}");
        }
    }
    let off = [("off every face", on_spring(12.0, 0.3, 0.2)), ("on an edge", on_spring(11.0, 1.0, 0.2))];
    for (what, p) in off {
        let (now, asks) = spring_face("F1:face:4", p, By::Release);
        assert!(asks && now != "F1:face:4" && now.ends_with("F1:face:4"), "{what}: {now}");
    }
    for name in ["F1:face:0", "F1:face:3"] {
        assert_eq!(spring_face(name, outer, By::Poles), (name.into(), false), "saved on scx");
    }
}

/// An edge between two such faces is the one under its point too. The end of a coil is whole in
/// both kernels, its walls were not: a round that stays on the piece picked asks for a wall's edge.
#[test]
fn a_coils_edge_saved_by_its_places_on_solidcore_is_the_one_under_its_point() {
    let rounded = |at: [f64; 3], chain: bool| {
        let mut doc = design(vec![spring()]);
        round(&mut doc, "F1:face:8|F1:face:9", at);
        let mut file = saved(&doc, By::Release);
        file["features"][1]["tangent_chain"] = json!(chain);
        let opened = open(&file);
        let name = last_name(&opened);
        let asks = opened.load_warnings.iter().any(|w| w.contains("pick it again"));
        assert_eq!(asks, name.starts_with(LEGACY_MARK), "{name}: {:?}", opened.load_warnings);
        (!asks).then(|| {
            let mut model = Model::new();
            model.evaluate(&opened);
            let body = model.state_before(opened.features[1].id).bodies[0].clone();
            let at = Vec3::new(at[0], at[1], at[2]);
            let hit = crate::name_lookup::locate_edge(&body, &name, at).unwrap();
            assert!(solidcraft_kernel::edge_closest_point(&body.body, hit.edge, at).unwrap().unwrap().dist(at) < 1e-3, "{name}");
            name
        })
    };
    let (end, wall) = (on_spring(11.0, 0.3, 0.0), on_spring(11.0, 1.0, 0.2));
    assert!(rounded(end, true).unwrap().contains(":start"));
    assert_eq!(rounded(end, false), rounded(end, true));
    assert!(rounded(wall, true).is_some());
    assert_eq!(rounded(wall, false), None, "a piece of it alone was rounded");
    assert_eq!(rounded(on_spring(10.0, 0.0, 0.5), true), None, "inside the wire");
}

/// The body `features` make, with a point inside each of its faces beside the face's name.
fn faces_of(features: &[Value]) -> Vec<(String, [f64; 3])> {
    let mut model = Model::new();
    model.evaluate(&design(features.to_vec()));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let body = model.state().bodies[0].clone();
    let at = |f: usize| body.body.point_inside_face(f).map(|p| [p.x, p.y, p.z]).unwrap();
    face_names(&body).iter().enumerate().map(|(f, name)| (name.clone(), at(f))).collect()
}

/// The other features whose faces solidcore placed otherwise: a wedge's last two are the other way
/// round, and a dome's are its own there and pieces of the domed wall here. Each is the one under
/// its point, whatever its place says; and a point on a wall that was there before the dome asks.
#[test]
fn a_wedges_and_a_domes_faces_saved_by_their_places_are_the_ones_under_their_points() {
    let picked = |features: &[Value], name: &str, at: [f64; 3]| {
        let mut doc = design(features.to_vec());
        doc.add_feature(kind(json!({"type": "offset_face", "faces": [at], "distance": "1"})), Some("Move")).unwrap();
        let mut file = saved(&doc, By::Release);
        file["features"][features.len()]["face_names"] = json!([name]);
        let opened = open(&file);
        let back: Value = serde_json::from_str(&opened.to_json()).unwrap();
        let now = back["features"][features.len()]["face_names"][0].as_str().unwrap().to_string();
        assert_eq!(opened.load_warnings.is_empty(), !now.starts_with(LEGACY_MARK), "{now}: {:?}", opened.load_warnings);
        now
    };
    let wedge = [json!({"type": "wedge", "corner": [0.0, 0.0, 0.0], "length": "20", "width": "10", "height": "8",
        "top_x_min": "5", "top_x_max": "12", "top_z_min": "2", "top_z_max": "6", "operation": "new_body"})];
    let walls = faces_of(&wedge);
    assert_eq!(walls.len(), 6);
    for (name, at) in &walls {
        for place in 0..6 {
            assert_eq!(picked(&wedge, &format!("F1:face:{place}"), *at), *name, "from place {place}");
        }
    }
    let block = json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "20", "width": "20", "height": "8", "operation": "new_body"});
    let domed = [block, json!({"type": "dome", "face": [10.0, 10.0, 8.0], "height": "3"})];
    let (mut of_dome, mut before) = (0, 0);
    for (name, at) in &faces_of(&domed) {
        let now = picked(&domed, "F2:face:2", *at);
        if at[2] > 8.0 {
            assert_eq!(now, *name, "{at:?}");
            of_dome += 1;
        } else {
            assert!(now.starts_with(LEGACY_MARK), "{name} was there before the dome: {now}");
            before += 1;
        }
    }
    assert_eq!((of_dome, before), (4, 5));
}

/// A quarter of a cylinder of radius 10, made longer by 5 along its tangent: solidcore made its wall
/// anew and counted it as Extend's (`F3:face:0`), here it is the wall it was, `F2:side:a1`. A face
/// saved by that count is the wall under its point. A block's side that the same count names, which
/// no Extend made longer, is still asked for again.
#[test]
fn an_extended_sheets_face_saved_by_its_place_is_the_wall_under_its_point() {
    let sheet = [
        json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": {"counters": {"a": 1}, "constraints": [],
            "points": [{"id": "origin", "fixed": true, "pos": [0.0, 0.0]}, {"id": "a1.center", "fixed": false, "pos": [0.0, 0.0]},
                {"id": "a1.start", "fixed": false, "pos": [10.0, 0.0]}, {"id": "a1.end", "fixed": false, "pos": [0.0, 10.0]}],
            "curves": [{"id": "a1", "type": "arc", "construction": false, "c": 1, "a": 2, "b": 3}]}}),
        json!({"type": "surface_extrude", "sketch": 1, "curves": ["a1"], "whole_curves": true, "body_names": ["QC"],
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "20"}}),
        json!({"type": "surface_extend", "body": "QC", "distance": "5", "edges": [[0.0, 10.0, 10.0]], "mode": "tangent",
            "picks_on_bodies": true, "stays_surface": true}),
    ];
    let picked = |features: &[Value], name: &str, at: [f64; 3]| {
        let mut doc = design(features.to_vec());
        doc.add_feature(kind(json!({"type": "split_face", "faces": [at], "plane": {"type": "origin", "name": "YZ"}})), None).unwrap();
        let mut file = saved(&doc, By::Release);
        file["features"][features.len()]["face_names"] = json!([name]);
        open(&file).features.last().unwrap().face_names[0].clone()
    };
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(picked(&sheet, "F3:face:0", [half, half, 10.0]), "F2:side:a1");
    let off = picked(&sheet, "F3:face:0", [0.0, 0.0, 10.0]);
    assert!(off.starts_with(LEGACY_MARK), "a point on no face: {off}");
    let block = |x: f64| json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "20", "width": "20", "height": "8", "operation": "new_body"});
    let other = picked(&[block(0.0), block(50.0)], "F2:face:0", [20.0, 10.0, 4.0]);
    assert!(other.starts_with(LEGACY_MARK), "another feature's face: {other}");
}

/// The face a sheet is trimmed or a body is split with is on the tool's body, which the feature
/// names beside the point: it is looked for there, though the point is on the sheet that is cut as
/// well (`trim-spline-tool-on-rim-0.75.0.sc`). A place that tells of a feature which made no face
/// of the tool is still asked for again.
#[test]
fn a_tool_face_saved_by_its_place_is_looked_for_on_the_tools_body() {
    let line = |a: [f64; 2], b: [f64; 2]| {
        json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": {"counters": {"l": 1}, "constraints": [],
            "points": [{"id": "origin", "fixed": true, "pos": [0.0, 0.0]}, {"id": "l1.start", "fixed": false, "pos": a},
                {"id": "l1.end", "fixed": false, "pos": b}],
            "curves": [{"id": "l1", "type": "line", "construction": false, "a": 1, "b": 2}]}})
    };
    let wall = |sketch: u64| {
        json!({"type": "surface_extrude", "sketch": sketch, "curves": ["l1"], "whole_curves": true,
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "20"}})
    };
    let walls = [line([0.0, 0.0], [20.0, 0.0]), wall(1), line([10.0, -10.0], [10.0, 10.0]), wall(3)];
    let plane = json!({"type": "origin", "name": "XY"});
    let far = json!({"body": "Cut", "point": [2.0, 0.0, 10.0]});
    // Each feature that names the body beside the face picked, with its face names before that one.
    // The pick is on both sheets at x = 10, y = 0, where they cross.
    type Made<'a> = Box<dyn Fn([f64; 3]) -> Value + 'a>;
    let on_tool = |at: [f64; 3]| json!({"body": "Tool", "point": at});
    let first = vec!["F2:side:l1"];
    let cases: Vec<(Made<'_>, Vec<&str>)> = vec![
        (Box::new(|at| json!({"type": "surface_trim", "body": "Cut", "keep": [2.0, 0.0, 10.0], "plane": plane, "tool": on_tool(at)})), vec![]),
        (Box::new(|at| json!({"type": "split", "body": "Cut", "plane": plane, "tool": on_tool(at)})), vec![]),
        (
            Box::new(
                |at| json!({"type": "surface_extend", "body": "Cut", "edges": [[0.0, 0.0, 10.0]], "distance": "0", "up_to": {"face": on_tool(at)}}),
            ),
            vec![],
        ),
        (
            Box::new(|at| json!({"type": "split_face", "body": "Cut", "faces": [[2.0, 0.0, 10.0]], "plane": plane, "tool": on_tool(at)})),
            first.clone(),
        ),
        (
            Box::new(|at| json!({"type": "split_face", "faces": [[2.0, 0.0, 10.0]], "face_bodies": ["Cut"], "plane": plane, "tool": on_tool(at)})),
            first.clone(),
        ),
        (Box::new(|at| json!({"type": "surface_fillet", "a": far, "b": on_tool(at), "radius": "1"})), first.clone()),
        (Box::new(|at| json!({"type": "surface_chamfer", "a": far, "b": on_tool(at), "distance": "1"})), first),
        (Box::new(|at| json!({"type": "surface_untrim", "face": on_tool(at), "outer": true})), vec![]),
        (Box::new(|at| json!({"type": "thread", "face": at, "target_bodies": ["Tool"], "designation": "M8"})), vec![]),
    ];
    let moved = std::cell::Cell::new(false);
    let read = |last: Value, before: &[&str], name: &str, by: By| {
        let mut doc = design(walls.to_vec());
        for (wall, name) in [(1, "Cut"), (3, "Tool")] {
            doc.features[wall].body_names = vec![name.into()];
        }
        doc.add_feature(kind(last), None).unwrap();
        if moved.get() {
            doc.body_offsets.insert("Tool".into(), [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]]);
        }
        let mut file = saved(&doc, by);
        if by == By::ThisBuild {
            file["kernel"] = json!({"route": {"*": "scx"}});
        }
        let names: Vec<&str> = before.iter().copied().chain([name]).collect();
        file["features"][walls.len()]["face_names"] = json!(names);
        let opened = open(&file);
        let told = opened.load_warnings.iter().any(|w| w.contains("was found again on Tool"));
        let now = opened.features.last().unwrap().face_names.clone();
        assert_eq!(now[..before.len()], *before, "the names before it");
        (now[before.len()].clone(), told)
    };
    let mut wrong = Vec::new();
    for (made, before) in &cases {
        let at = [10.0, 0.0, 10.0];
        let mut check = |what: &str, got: (String, bool), want: (&str, bool)| {
            if (got.0.as_str(), got.1) != want {
                wrong.push(format!("{}, {what}: {got:?}, not {want:?}", made(at)));
            }
        };
        check("saved on solidcore", read(made(at), before, "F4:face:0", By::Release), ("F4:side:l1", false));
        check("the cut sheet's own face", read(made(at), before, "F2:face:0", By::Release), ("??F2:face:0", false));
        // A build that looked on the wrong sheet marked it, and saved it so.
        check("marked", read(made(at), before, "??F4:face:0", By::ThisBuild), ("F4:side:l1", true));
        // Not where the point is off the tool, or the name is another feature's.
        check("marked, off the tool", read(made([10.5, 0.0, 10.0]), before, "??F4:face:0", By::ThisBuild), ("??F4:face:0", false));
        check("marked, another's name", read(made(at), before, "??F2:face:0", By::ThisBuild), ("??F2:face:0", false));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A tool moved 5 mm aside: a trim, an extension and a split of a body's faces keep the point where the tool is shown.
    moved.set(true);
    for (made, before) in [&cases[0], &cases[2], &cases[3]] {
        for (at, held) in [(15.0, true), (10.0, false)] {
            let ask = made([at, 0.0, 10.0]);
            let now = read(ask.clone(), before, "F4:face:0", By::Release).0;
            assert_eq!(now, if held { "F4:side:l1" } else { "??F4:face:0" }, "{ask}");
            let again = read(ask.clone(), before, "??F4:face:0", By::ThisBuild);
            assert_eq!(again, (now, held), "{ask}");
        }
    }
}

/// 0.69.0 made some rounds along an arc in two faces, both named after the first edge of the chain:
/// `F2:blend(F1:side:l1|F1:top)#[F1:side:a1]#2`. Here each round is one face, named after its own
/// edge. An extrude that ends on such a piece takes the one face under the saved point. A point on
/// two faces, or 0.01 mm off the round, asks for the pick again, though a lookup would take the
/// round for the second. So does a feature that works on the face itself: the whole round is more
/// than the piece that was picked.
#[test]
fn a_numbered_piece_of_a_round_that_is_whole_is_the_face_under_its_point() {
    let block = json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "20", "width": "20", "height": "8", "operation": "new_body"});
    // Both top edges along Y: the axes of the rounds are at x = 1 and x = 19, z = 7.
    let rounds = json!({"type": "fillet", "edges": [[0.0, 10.0, 8.0], [20.0, 10.0, 8.0]], "radius": "1"});
    let part = [block, rounds];
    let blends: Vec<_> = faces_of(&part).into_iter().filter(|(name, _)| name.starts_with("F2:blend(")).collect();
    let named = |low: bool| blends.iter().find(|(_, at)| (at[0] < 10.0) == low).unwrap().0.clone();
    let (first, second) = (named(true), named(false));
    assert!(blends.len() == 2 && first != second, "{blends:?}");
    let piece = format!("{first}#[F1:+y]#2");
    let read = |features: &[Value], at: [f64; 3], last: Value| {
        let mut doc = design(features.to_vec());
        doc.add_feature(kind(last), None).unwrap();
        let mut file = saved(&doc, By::Release);
        file["features"][features.len()]["face_names"] = json!([piece]);
        let opened = open(&file);
        let now = opened.features.last().unwrap().face_names[0].clone();
        assert_eq!(opened.load_warnings.iter().any(|w| w.contains("pick it again")), now.starts_with(LEGACY_MARK), "{at:?}: {now}");
        now
    };
    let sketch = json!({"type": "sketch",
        "plane": {"type": "custom", "plane": {"origin": [0.0, 0.0, 12.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}},
        "sketch": {"constraints": [], "counters": {"c": 1},
            "curves": [{"c": 1, "construction": false, "id": "c1", "r": 0.1, "type": "circle"}],
            "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "c1.center", "pos": [19.7, 10.0]}]}});
    let with_sketch = [part.as_slice(), &[sketch]].concat();
    let pin_to = |at: [f64; 3]| {
        read(
            &with_sketch,
            at,
            json!({"type": "extrude", "sketch": 3, "profiles": {"type": "all"}, "operation": "new_body",
                "extent": {"convention": "total_distance", "direction": "negative", "distance": "1", "to": at}}),
        )
    };
    let on_round = [19.7, 10.0, 7.0 + (1.0_f64 - 0.49).sqrt()];
    assert_eq!(pin_to(on_round), second, "the one round under the point");
    assert!(pin_to([19.0, 10.0, 8.0]).starts_with(LEGACY_MARK), "on the round and the top");
    assert!(pin_to([19.7, 10.0, on_round[2] + 0.01]).starts_with(LEGACY_MARK), "on no face");
    let moved = read(&part, on_round, json!({"type": "offset_face", "faces": [on_round], "distance": "0.1"}));
    assert!(moved.starts_with(LEGACY_MARK), "a feature that works on the face: {moved}");
}

/// A sheet on y = 0 over the square 0 to 20 in x and z, thickened by 2, with a round of 0.5 on the
/// edge that `name` finds, picked at `at`. The four walls are named after the sheet's numbered edges.
fn round_on_a_thickened_square(name: &str, at: [f64; 3]) -> Document {
    let mut doc = design(vec![
        json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": {"counters": {"l": 1}, "constraints": [],
            "points": [{"id": "origin", "fixed": true, "pos": [0.0, 0.0]}, {"id": "l1.start", "fixed": false, "pos": [0.0, 0.0]},
                {"id": "l1.end", "fixed": false, "pos": [20.0, 0.0]}],
            "curves": [{"id": "l1", "type": "line", "construction": false, "a": 1, "b": 2}]}}),
        json!({"type": "surface_extrude", "sketch": 1, "curves": ["l1"], "whole_curves": true,
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "20"}}),
        json!({"type": "thicken", "bodies": ["Sheet"], "thickness": "2", "operation": "new_body"}),
        json!({"type": "fillet", "body": "Plate", "edges": [at], "radius": "0.5"}),
    ]);
    doc.features[1].body_names = vec!["Sheet".into()];
    doc.features[2].body_names = vec!["Plate".into()];
    doc.features.last_mut().unwrap().edge_names = vec![name.into()];
    doc
}

/// The middles of the sheet's four sides, each on the plate's edge beside the sheet's face.
const SQUARE_SIDES: [[f64; 3]; 4] = [[0.0, 0.0, 10.0], [20.0, 0.0, 10.0], [10.0, 0.0, 0.0], [10.0, 0.0, 20.0]];

/// The plate of [`round_on_a_thickened_square`] after its first `features` features.
fn plate(doc: &Document, features: usize) -> ModelBody {
    let mut doc = doc.clone();
    doc.features.truncate(features);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    model.state().bodies.iter().find(|b| b.name == "Plate").unwrap().clone()
}

/// The names of the edges at the middles of the four sides, on the plate before it is rounded.
fn square_names() -> Vec<String> {
    let body = plate(&round_on_a_thickened_square("", SQUARE_SIDES[0]), 3);
    let names = crate::naming::edge_names(&body);
    let at = |p: &[f64; 3]| {
        let p = Vec3::new(p[0], p[1], p[2]);
        let on = (0..names.len()).filter(|i| solidcraft_kernel::edge_distance(&body.body, *i, p).unwrap().is_some_and(|d| d < 1e-9));
        let on: Vec<usize> = on.collect();
        assert_eq!(on.len(), 1, "{p}");
        names[on[0]].clone()
    };
    SQUARE_SIDES.iter().map(at).collect()
}

/// A wall of a thickened sheet is named after the sheet's edge, with that edge's number inside the
/// wall's name: `F2:side:l1|F3:blend(F2:side:l1~2)`. The kernels number the edges differently, so
/// where a release's number gives another edge than the one the saved point is on, the point says
/// which was picked (`thickened-loft-rim-round-0.69.0.sc`). A point at a corner is on two edges,
/// and one beside the plate on none: there the number stays.
#[test]
fn a_number_inside_a_walls_name_gives_way_to_the_saved_point() {
    let names = square_names();
    assert!(names.iter().all(|n| n.contains("blend(") && n.contains('~')), "{names:?}");
    assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), 4, "{names:?}");
    let opened = |name: &str, at: [f64; 3]| last_name(&open(&saved(&round_on_a_thickened_square(name, at), By::Release)));
    for given in &names {
        for (at, meant) in SQUARE_SIDES.iter().zip(&names) {
            assert_eq!(&opened(given, *at), meant, "{given} at {at:?}");
        }
        for nowhere in [[0.0, 0.0, 0.0], [10.0, -30.0, 10.0]] {
            assert_eq!(&opened(given, nowhere), given, "at {nowhere:?}");
        }
    }
}

/// The same in a design whose names were already rewritten, by a build that took the number for
/// another edge: a round goes to the edge its saved point is on while the plate has the box it was
/// picked on. On a plate of another box the point may be stale, and the number stays.
#[test]
fn a_round_saved_under_another_walls_number_is_on_the_edge_it_was_picked_on() {
    let names = square_names();
    // The round takes the edge away: the nearest one left is a rail, 0.5 from it.
    let rounded = |body: &ModelBody, p: [f64; 3]| {
        let p = Vec3::new(p[0], p[1], p[2]);
        (0..body.body.topology().edge_count()).all(|i| solidcraft_kernel::edge_distance(&body.body, i, p).unwrap().is_none_or(|d| d > 0.4))
    };
    let whole = plate(&round_on_a_thickened_square("", SQUARE_SIDES[0]), 3).body.exact_bounds().unwrap();
    for (box_moved, wins) in [(0.0, 0), (5.0, 1)] {
        let mut doc = round_on_a_thickened_square(&names[1], SQUARE_SIDES[0]);
        let max = whole.max + Vec3::new(box_moved, 0.0, 0.0);
        doc.features.last_mut().unwrap().edge_refs = vec![crate::EdgeRef { dir: Vec3::ZERO, min: whole.min, max }];
        let body = plate(&open(&saved(&doc, By::ThisBuild)), 4);
        for (side, at) in SQUARE_SIDES.iter().enumerate() {
            assert_eq!(rounded(&body, *at), side == wins, "side {side}, the box moved by {box_moved}");
        }
    }
}

/// Two tori about one axis: a ring of radius 5 at 20 from it, and one of radius 4 at 14 from it and
/// 3 higher. They cross in two circles, whose radii and heights are where the two sections meet. A
/// circle's saved point is its start, where the seams of both tori end too, so three edges are
/// there; only the circle lies between the two. An edge between the two bands solidcore made of one
/// torus is none of them, and asks.
#[test]
fn the_edge_where_two_tori_cross_is_found_where_their_seams_end() {
    let torus = |z: f64, major: &str, minor: &str, operation: &str| json!({"type": "torus", "center": [0.0, 0.0, z], "major": major, "minor": minor, "operation": operation});
    let tori = || vec![torus(0.0, "20", "5", "new_body"), torus(3.0, "14", "4", "join")];
    // The sections are circles about (20, 0) and (14, 3) in the plane of the axis.
    let apart = 45.0_f64.sqrt();
    let along = (25.0 - 16.0 + 45.0) / (2.0 * apart);
    let across = (25.0 - along * along).sqrt();
    let (to, side) = ([-6.0 / apart, 3.0 / apart], [3.0 / apart, 6.0 / apart]);
    for turn in [-1.0, 1.0] {
        let [r, z] = [0, 1].map(|i| [20.0, 0.0][i] + to[i] * along + side[i] * across * turn);
        let named = |name: &str| {
            let mut doc = design(tori());
            round(&mut doc, name, [r, 0.0, z]);
            let opened = open(&saved(&doc, By::Release));
            (last_name(&opened), opened)
        };
        let (name, opened) = named("F1:face:0|F2:face:1");
        assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
        assert!(name.starts_with("F1:face:0|F2:side"), "{name}");
        assert!((height(&design(tori()), &name, Vec3::new(r, 0.0, z)) - z).abs() < 1e-9, "the circle at that height");
        let (band, _) = named("F2:face:1|F2:face:2");
        assert!(band.starts_with(LEGACY_MARK), "no edge here is between two faces of one torus: {band}");
    }
}

/// A block 500 long whose top was moved up by 1 mm, less than a pick's reach on a part that size
/// (2/1000 of it). The top's edge is at the saved point only since the move, so it is the edge the
/// move's face is on. A point on the bottom's edge, which was there before, asks.
#[test]
fn an_edge_a_feature_moved_by_less_than_a_picks_reach_is_told_from_the_edge_before() {
    let block = json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "500", "width": "80", "height": "30", "operation": "new_body"});
    let raise = json!({"type": "offset_face", "faces": [[250.0, 40.0, 30.0]], "distance": "1"});
    let named = |at: [f64; 3]| {
        let mut doc = design(vec![block.clone(), raise.clone()]);
        round(&mut doc, "F1:+x|F2:face:3", at);
        last_name(&open(&saved(&doc, By::Release)))
    };
    let top = named([500.0, 40.0, 31.0]);
    assert!(!top.starts_with(LEGACY_MARK), "{top}");
    let bottom = named([500.0, 40.0, 0.0]);
    assert!(bottom.starts_with(LEGACY_MARK), "there before the move: {bottom}");
}

/// The one face of the body `features` make that `at` lies on.
fn under(features: &[Value], at: Vec3) -> usize {
    let mut model = Model::new();
    model.evaluate(&design(features.to_vec()));
    let body = model.state().bodies[0].clone();
    let on: Vec<usize> = (0..body.body.face_count()).filter(|&f| body.body.point_lies_on_face(f, at, 1e-6).unwrap().is_some()).collect();
    assert_eq!(on.len(), 1, "{at:?} on {on:?}");
    on[0]
}

/// The body `features` make, and a sketch attached to its face `face` with the pick `at`, after them.
fn attached(features: &[Value], face: usize, at: Vec3) -> (Document, crate::ModelBody) {
    let mut doc = design(features.to_vec());
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let body = model.state().bodies[0].clone();
    let plane = solidcraft_values::Plane { origin: at, ..body.body.planar_face(face).unwrap() };
    let anchor = doc.capture_face_anchor(&body, face, &plane, &[], 0, &[]).unwrap();
    let plane = crate::PlaneRef::Face { plane, at, name: Some(face_names(&body)[face].clone()), anchor: Some(Box::new(anchor)), centred: false };
    doc.add_feature(crate::FeatureKind::Sketch { plane, sketch: Default::default() }, Some("On")).unwrap();
    (doc, body)
}

/// `doc`, whose last feature is a sketch on a face, opened as solidcore saved it with the face named
/// `name`: the face's name now, and the plane the sketch is built in, or why it is not.
fn reattached(doc: &Document, name: &str) -> (String, std::result::Result<solidcraft_values::Plane, String>) {
    let mut file = saved(doc, By::Release);
    let last = doc.features.len() - 1;
    file["features"][last]["plane"]["name"] = json!(name);
    file["features"][last]["plane"]["anchor"]["target"]["name"] = json!(crate::naming::strip_piece(name));
    let opened = open(&file);
    let mut model = Model::new();
    model.evaluate(&opened);
    let id = opened.features[last].id;
    let built = match &model.result(id).unwrap().error {
        Some(error) => Err(error.to_string()),
        None => Ok(model.state().sketch(id).unwrap().plane),
    };
    let crate::FeatureKind::Sketch { plane: crate::PlaneRef::Face { name, .. }, .. } = &opened.features[last].kind else { panic!("on a face") };
    (name.clone().unwrap(), built)
}

/// A sketch on a face that a count alone tells, here on the four outer sides and an end of a square
/// tube 40 x 40 x 3, 200 long: whatever count solidcore gave the face, the sketch stays in the plane
/// it was saved in, on the face under its pick, and does not move to the face that has that count
/// now. Where the side was split through the pick, two faces fit, and a count no face has is still lost.
#[test]
fn a_sketch_on_a_counted_face_stays_in_the_plane_it_was_saved_in() {
    let path = json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": {
        "points": [{"id": "origin", "fixed": true, "pos": [0.0, 0.0]}, {"id": "a", "fixed": false, "pos": [0.0, 0.0]},
            {"id": "b", "fixed": false, "pos": [200.0, 0.0]}],
        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false}], "constraints": []}});
    let tube = json!({"type": "frame_member", "path_sketch": 1,
        "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"}}});
    let member = [path, tube];
    let faces = faces_of(&member);
    let side = [100.0, 20.0, 0.0];
    for at in [side, [100.0, -20.0, 0.0], [100.0, 0.0, 20.0], [100.0, 0.0, -20.0], [200.0, 18.5, 0.0]] {
        let point = Vec3::new(at[0], at[1], at[2]);
        let face = under(&member, point);
        let (doc, body) = attached(&member, face, point);
        let on = body.body.planar_face(face).unwrap();
        for count in 0..faces.len() + 2 {
            let (now, built) = reattached(&doc, &format!("F2:l1:face:{count}"));
            let built = built.unwrap_or_else(|e| panic!("{at:?} counted {count}: {e}"));
            assert_eq!(now, faces[face].0, "{at:?} counted {count}");
            assert!(built.normal().dot(on.normal()) > 1.0 - 1e-12 && built.origin.dist(point) < 1e-9, "{at:?} counted {count}: {built:?}");
        }
    }
    let split = json!({"type": "split_face", "faces": [side],
        "plane": {"type": "custom", "plane": {"origin": side, "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}}});
    let parted = [member[0].clone(), member[1].clone(), split];
    assert_eq!(faces_of(&parted).len(), faces.len() + 1, "the side in two");
    // Attached to the whole side at the pick, with the split made before the sketch.
    let point = Vec3::new(side[0], side[1], side[2]);
    let (mut doc, _) = attached(&member, under(&member, point), point);
    let on = doc.features.pop().unwrap();
    doc.add_feature(kind(parted[2].clone()), None).unwrap();
    doc.add_feature(on.kind, Some("On")).unwrap();
    let (now, built) = reattached(&doc, "F2:l1:face:30");
    assert!(now == "F2:l1:face:30" && built.is_err(), "two pieces hold the pick: {now}, {built:?}");
}

/// A 20 x 10 x 5 mm block given as 12 triangles and made a solid by Convert Mesh. A design saved on
/// solidcore names its faces with the digest of the mesh, the tolerance and solidcore's order of
/// faces: with the same mesh and tolerance the sketch on any of them stays in its plane, whatever
/// the count. A name with the digest of another tolerance is of another conversion, and stays lost.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_sketch_on_a_converted_mesh_saved_on_solidcore_stays_only_on_the_same_conversion() {
    let positions: Vec<Vec3> = (0..8).map(|i| Vec3::new([0.0, 20.0][i & 1], [0.0, 10.0][i >> 1 & 1], [0.0, 5.0][i >> 2])).collect();
    let triangles: [[u32; 3]; 12] =
        [[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]];
    let flat: Vec<f64> = positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
    let mesh = [
        json!({"type": "mesh_import", "file": "block.stl", "body_names": ["Mesh"],
            "meshes": [{"name": "Mesh", "positions": flat, "triangles": triangles.concat()}]}),
        json!({"type": "mesh_convert", "body": "Mesh", "tolerance": "0.01 mm"}),
    ];
    let faces = faces_of(&mesh);
    assert_eq!(faces.len(), 6);
    let [flat_faces, facets] = crate::lineage::digests_on_solidcore(&positions, &triangles, 0.01);
    let [other, _] = crate::lineage::digests_on_solidcore(&positions, &triangles, 0.02);
    for (face, (name, at)) in faces.iter().enumerate() {
        let (doc, _) = attached(&mesh, face, Vec3::new(at[0], at[1], at[2]));
        for count in 0..6 {
            for digest in [&flat_faces, &facets] {
                let (now, built) = reattached(&doc, &format!("F2:mesh:{digest}:face:{count}"));
                assert_eq!(now, *name, "counted {count}");
                assert!(built.unwrap().origin.dist(Vec3::new(at[0], at[1], at[2])) < 1e-9);
            }
            let lost = format!("F2:mesh:{other}:face:{count}");
            let (now, built) = reattached(&doc, &lost);
            assert!(now == lost && built.is_err(), "another tolerance: {now}, {built:?}");
        }
    }
}
