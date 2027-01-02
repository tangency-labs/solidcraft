//! Designs a newer SolidCraft saved: they open, say so, and saving loses nothing.

use serde_json::{Value, json};

use crate::format::{DESIGN, FORMAT, format_string};
use crate::{Document, FeatureKind, Model, PlaneRef};

/// A real design: a sketched disc and its extrusion, and a parameter.
fn design() -> Document {
    use solidcraft_sketch::Sketch;
    let mut d = Document::new("Plate");
    d.set_param("depth", "5 mm", Some("mm"), None).unwrap();
    let mut sketch = Sketch::new();
    sketch.add_circle(cad_values::Vec2::new(0.0, 0.0), 10.0, None, None).unwrap();
    let base = d.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Base")).unwrap();
    d.add_feature(extrude(base), Some("Pad")).unwrap();
    d
}

fn extrude(sketch: u64) -> FeatureKind {
    FeatureKind::Extrude {
        thin: None,
        sketch: crate::SketchId(sketch),
        profiles: crate::ProfileSel::All,
        extent: serde_json::from_value(json!({"distance": "depth"})).unwrap(),
        operation: crate::Operation::NewBody,
        targets: vec![],
        target_features: Vec::new(),
    }
}

fn saved(d: &Document) -> Value {
    serde_json::from_str(&d.to_json()).unwrap()
}

/// `(body name, volume)` of everything the design builds, and the error of each feature.
fn built(d: &Document) -> (Vec<(String, f64)>, Vec<Option<String>>) {
    let mut model = Model::default();
    model.evaluate(d);
    let bodies = model.state().bodies.iter().map(|b| (b.name.clone(), b.body.volume_at(0.01).unwrap())).collect();
    (bodies, model.results.iter().map(|r| r.error.clone()).collect())
}

fn newer() -> String {
    format_string(FORMAT + 1)
}

#[test]
fn one_format_newer_with_nothing_unknown_opens_with_the_same_bodies() {
    let original = design();
    let mut file = saved(&original);
    file["format"] = json!(newer());
    let opened = Document::from_json(&file.to_string()).unwrap();
    let (bodies, errors) = built(&opened);
    assert_eq!((bodies.clone(), errors), built(&original));
    assert_eq!(bodies.len(), 1);
    assert_eq!(opened.features, original.features);
    let notice = opened.newer_file.as_ref().unwrap().notice();
    assert_eq!(
        notice,
        format!("Saved by a newer SolidCraft (format {}, this version reads up to {FORMAT}). If something's missing, update.", FORMAT + 1)
    );
    assert!(opened.newer_file.as_ref().unwrap().not_understood.is_empty());
    // Saved, it still says what it is; read again, the same.
    let again = saved(&opened);
    assert_eq!(again["format"], json!(newer()));
    assert_eq!(Document::from_json(&opened.to_json()).unwrap(), opened);
}

/// Every weld opens beside one in a symbol standard only the newer build has, which asks two settings of its
/// own: those are named and go back into the file. On a weld in a standard we have a setting we don't know still
/// keeps the welds out, and they go back whole.
#[test]
fn a_weld_in_a_newer_symbol_standard_opens_and_loses_nothing() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["welds"] = json!([
        {"id": 42, "number": 1, "settings": {
            "weld_type": "fillet", "size": {"a": 3.0}, "symbol_standard": "gost_9_999_2031", "joint_number": "5264-80", "joint_codes": ["T1"]
        }},
        {"id": 43, "number": 2, "settings": {"weld_type": "fillet", "size": {"a": 4.0}}}
    ]);
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.welds.iter().map(|w| w.id).collect::<Vec<_>>(), [42, 43]);
    assert_eq!(opened.welds[0].settings.symbol_standard, "gost_9_999_2031");
    let said = opened.newer_file.as_ref().unwrap().not_understood.join("\n");
    assert!(said.contains("joint_number") && said.contains("joint_codes") && !said.contains("section"), "{said}");
    assert!(opened.load_warnings.iter().any(|warning| warning.contains("\"gost_9_999_2031\"")), "{:?}", opened.load_warnings);
    let kept = |opened: &Document| {
        let again = saved(opened);
        for key in ["symbol_standard", "joint_number", "joint_codes"] {
            assert_eq!(again["welds"][0]["settings"][key], file["welds"][0]["settings"][key], "{key}");
        }
    };
    kept(&opened);
    // the welds changed here
    let another = crate::weld::WeldRecord { id: 44, number: 3, ..opened.welds[1].clone() };
    opened.welds.push(another);
    opened.welds[0].settings.size.insert("a".into(), 5.0);
    kept(&opened);
    assert_eq!(saved(&opened)["welds"].as_array().unwrap().len(), 3);

    file["welds"][0]["settings"]["symbol_standard"] = json!("aws_a2_4_2020");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.welds.is_empty());
    assert_eq!(saved(&opened)["welds"], file["welds"]);
}

/// A weld in a newer build's symbol standard, put in one we have and saved: what the old standard asked does not go back
/// into the file, where it would keep every weld out at the next opening, and the save names it. A weld left in the
/// newer standard keeps its own.
#[test]
fn a_weld_put_in_a_symbol_standard_we_have_leaves_the_settings_of_the_newer_one() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    let theirs = json!({"weld_type": "fillet", "size": {"a": 3.0}, "symbol_standard": "gost_9_999_2031", "joint_number": "5264-80"});
    file["welds"] = json!([
        {"id": 42, "number": 1, "settings": theirs.clone()},
        {"id": 43, "number": 2, "settings": {"weld_type": "fillet", "size": {"a": 4.0}}},
        {"id": 44, "number": 3, "settings": theirs}
    ]);
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert!(crate::newer_file::not_kept(&opened).is_empty());
    opened.welds[0].settings.symbol_standard = "aws_a2_4_2020".into();
    let lost = crate::newer_file::not_kept(&opened);
    assert!(matches!(lost.as_slice(), [lost] if lost.contains("`joint_number` of weld W1")), "{lost:?}");
    let again = saved(&opened);
    assert!(again["welds"][0]["settings"].get("joint_number").is_none());
    assert_eq!(again["welds"][2]["settings"]["joint_number"], json!("5264-80"));

    let reopened = Document::from_json(&again.to_string()).unwrap();
    let standards: Vec<_> = reopened.welds.iter().map(|weld| (weld.id, weld.settings.symbol_standard.as_str())).collect();
    assert_eq!(standards, [(42, "aws_a2_4_2020"), (43, "iso2553_2019_a"), (44, "gost_9_999_2031")]);
    assert!(crate::newer_file::not_kept(&reopened).is_empty());
}

#[test]
fn an_unknown_change_opens_with_a_warning_and_stays_on_the_file() {
    let original = design();
    let mut file = saved(&original);
    file["format_pending"] = json!(["a-later-change"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    let report = opened.newer_file.as_ref().unwrap();
    assert_eq!(report.unknown_changes, ["a-later-change"]);
    assert!(report.notice().contains("a-later-change") && report.notice().starts_with("Saved by a newer SolidCraft"), "{}", report.notice());
    assert_eq!(built(&opened), built(&original));
    let again = saved(&opened);
    assert_eq!(again["format"], json!(format_string(FORMAT)));
    assert!(again["format_pending"].as_array().unwrap().contains(&json!("a-later-change")));
    assert_eq!(Document::from_json(&opened.to_json()).unwrap(), opened);
}

/// A file that names a change this build doesn't know, but not the one that made tangents exact,
/// is marked as saved before that one (#39671); one that names both is not. The file is of the
/// format that change became part of: a later one has it without naming it.
#[test]
fn a_file_with_an_unknown_change_still_says_its_tangents_were_estimated() {
    let mut file = saved(&design());
    file["format"] = json!(format_string(106));
    for (named, estimated) in [(json!(["a-later-change"]), true), (json!(["a-later-change", crate::format::TANGENTS_EXACT]), false)] {
        file["format_pending"] = named;
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert!(opened.newer_file.is_some());
        assert_eq!(opened.tangents_estimated, estimated, "{}", file["format_pending"]);
    }
}

/// A design of format 98 keeps its joint origins at the face centres it was saved with (#39653),
/// also when it says it has a change this build doesn't know; saved and read again, the mark stays.
#[test]
fn an_unknown_change_leaves_an_older_designs_joint_origins_where_they_were() {
    use crate::joints::{JointOrigin, NamedOrigin, Snap};
    let mut original = design();
    let snap = Snap::FaceCenter { pick: cad_values::Vec3::new(0.0, 0.0, 5.0), face: None, x: None, mesh_centre: false };
    original.assembly.origins.push(NamedOrigin { name: "Seat".into(), origin: JointOrigin::new(0, snap), export_frame: false });
    let marked = |d: &Document| matches!(d.assembly.origins[0].origin.snap, Snap::FaceCenter { mesh_centre: true, .. });
    let mut file = saved(&original);
    for (format, pending, want) in [(98, json!([]), true), (98, json!(["a-later-change"]), true), (FORMAT, json!(["a-later-change"]), false)] {
        file["format"] = json!(format_string(format));
        file["format_pending"] = pending.clone();
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert_eq!(marked(&opened), want, "format {format}, {pending}");
        assert_eq!(marked(&Document::from_json(&opened.to_json()).unwrap()), want, "format {format}, {pending}, read again");
    }
}

/// The file, with a feature of a kind this build doesn't have between the sketch and the pad.
fn with_unknown_feature() -> Value {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["format_pending"] = json!(["a-later-change"]);
    let future = json!({"id": 900, "name": "Lattice1", "type": "gyroid_lattice", "cell": 2.5, "nested": {"big": 1e300}, "suppressed": false});
    file["features"].as_array_mut().unwrap().insert(1, future);
    file
}

#[test]
fn an_unknown_feature_kind_opens_the_rest_and_reports_that_feature() {
    let file = with_unknown_feature();
    let opened = Document::from_json(&file.to_string()).unwrap();
    let report = opened.newer_file.as_ref().unwrap();
    assert!(report.not_understood.iter().any(|what| what.contains("Lattice1") && what.contains("gyroid_lattice")), "{:?}", report.not_understood);
    assert_eq!(opened.features.len(), 3);
    assert!(matches!(&opened.features[1].kind, FeatureKind::NewerFileFeature { raw } if raw.kind() == "gyroid_lattice"));
    let (bodies, errors) = built(&opened);
    assert_eq!(bodies.len(), 1, "the pad after it still builds");
    assert!(errors[0].is_none() && errors[2].is_none(), "{errors:?}");
    let why = errors[1].as_deref().unwrap();
    assert!(why.contains("newer SolidCraft") && why.contains("gyroid_lattice"), "{why}");
}

#[test]
fn saving_keeps_an_unknown_feature_as_the_file_had_it_and_the_files_number() {
    let file = with_unknown_feature();
    let opened = Document::from_json(&file.to_string()).unwrap();
    let again = saved(&opened);
    assert_eq!(again["format"], file["format"], "never a lower number");
    assert_eq!(again["format_pending"], file["format_pending"]);
    assert_eq!(again["features"][1], file["features"][1], "the feature as the file had it");
    assert_eq!(
        again["features"].as_array().unwrap().iter().map(|f| f["type"].clone()).collect::<Vec<_>>(),
        [json!("sketch"), json!("gyroid_lattice"), json!("extrude")]
    );
    assert_eq!(Document::from_json(&opened.to_json()).unwrap(), opened, "saved and read again, the same");
    // A rename here goes with it; the rest stays.
    let mut renamed = opened.clone();
    renamed.features[1].name = "Infill".into();
    let again = saved(&renamed);
    assert_eq!(again["features"][1]["name"], "Infill");
    assert_eq!(again["features"][1]["nested"], json!({"big": 1e300}));
}

#[test]
fn saving_keeps_fields_and_sections_this_version_doesnt_know() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["future_section"] = json!({"anything": [1, 2, 3]});
    file["features"][1]["draft_v2"] = json!({"angle": 3.0});
    file["params"][0]["future_note"] = json!("keep me");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(built(&opened).0.len(), 1);
    let report = opened.newer_file.as_ref().unwrap();
    for field in ["future_section", "draft_v2", "future_note"] {
        assert!(report.not_understood.iter().any(|what| what.contains(field)), "{field}: {:?}", report.not_understood);
    }
    let again = saved(&opened);
    assert_eq!(again["future_section"], file["future_section"]);
    assert_eq!(again["features"][1]["draft_v2"], file["features"][1]["draft_v2"]);
    assert_eq!(again["params"][0]["future_note"], "keep me");
    // They follow their records when the design changes around them.
    let mut changed = opened.clone();
    let id = changed.features[1].id;
    let first = changed.features[0].clone();
    changed.features.insert(0, first);
    changed.features[0].id = 777;
    assert_eq!(changed.feature(id).unwrap().name, "Pad");
    let again = saved(&changed);
    assert_eq!(again["features"][2]["draft_v2"], file["features"][1]["draft_v2"]);
    assert!(crate::newer_file::not_kept(&changed).is_empty());
}

#[test]
fn older_edits_keep_identification_on_the_same_output_without_a_finish() {
    use crate::component_color::Tint;
    let mut d = design();
    let pad = d.features[1].id;
    d.features[1].body_names = vec!["Stock".into()];
    d.appearances.bodies.insert("Stock".into(), crate::appearance::Look::custom([30, 40, 50], 1.));
    let grey = Tint { color: [130; 3], uniform: false };
    d.identification.bodies.insert("Stock".into(), grey);
    d.identification.features.insert(pad, [200, 30, 30]);

    // Run the compatibility writer with exactly the fields the earlier reader understood.
    let file = saved(&d);
    let mut known = file.clone();
    known.as_object_mut().unwrap().remove("identification").unwrap();
    let mut foreign = super::NewerFile::default();
    foreign.compare(&file, &known, "newer_file_feature", &[]);
    for rename in [false, true] {
        let mut old = Document::from_json(&known.to_string()).unwrap();
        old.appearances.bodies.clear();
        if rename {
            old.features[1].body_names[0] = "Plate".into();
            let other = old.add_feature(extrude(old.features[0].id), Some("Other")).unwrap();
            old.feature_mut(other).unwrap().body_names = vec!["Stock".into()];
        }
        let mut edited = saved(&old);
        assert!(edited.get("appearances").is_none());
        assert!(foreign.restore_into(&mut edited).is_empty());
        let reopened = Document::from_json(&edited.to_string()).unwrap();
        assert_eq!(reopened.identification_body(if rename { "Plate" } else { "Stock" }), Some(grey));
        assert_eq!(reopened.identification_body("Stock"), (!rename).then_some(grey));
        assert_eq!(reopened.identification_feature(pad).unwrap().color, [200, 30, 30]);
    }
}

#[test]
fn a_section_that_doesnt_read_is_left_out_named_and_kept() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["configs"] = json!({"columns": [{"unknown_future_column": "Body"}], "rules": {"unknown_future_rule": true}});
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(built(&opened).0.len(), 1);
    let report = opened.newer_file.as_ref().unwrap();
    assert!(report.not_understood.iter().any(|what| what.contains("configs")), "{:?}", report.not_understood);
    assert_eq!(saved(&opened)["configs"], file["configs"]);
    assert!(crate::newer_file::not_kept(&opened).is_empty());
}

#[test]
fn a_parameter_that_doesnt_read_is_left_out_named_and_kept() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["params"].as_array_mut().unwrap().push(json!({"name": "future", "expression": {"kind": "table"}}));
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(built(&opened).0.len(), 1);
    assert!(opened.newer_file.as_ref().unwrap().not_understood.iter().any(|what| what.contains("`future`")));
    let names: Vec<_> = saved(&opened)["params"].as_array().unwrap().iter().map(|p| p["name"].clone()).collect();
    assert!(names.contains(&json!("future")) && names.contains(&json!("depth")), "{names:?}");
}

/// A part's name is left out of the comparison only where this build reads the part.
#[test]
fn a_part_named_where_this_version_doesnt_read_it_is_kept() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["features"][1]["records_blob"] = json!("blobs/1.records");
    file["features"][1]["complex_blob"] = json!("blobs/2.complex");
    let opened = Document::from_json(&file.to_string()).unwrap();
    let said = &opened.newer_file.as_ref().unwrap().not_understood;
    assert_eq!(*said, ["field `features[Pad].complex_blob`", "field `features[Pad].records_blob`"]);
    assert_eq!(saved(&opened)["features"][1], file["features"][1]);
}

#[test]
fn what_cant_go_back_after_an_edit_is_said() {
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["configs"] = json!({"columns": [{"unknown_future_column": "Body"}]});
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(crate::newer_file::not_kept(&opened).is_empty());
    let mut edited = opened.clone();
    edited.favorites.insert("depth".into());
    assert!(crate::newer_file::not_kept(&edited).is_empty(), "an edit elsewhere costs nothing");
    let baseline: Value = saved(&edited);
    assert_eq!(baseline["configs"], file["configs"]);
}

#[test]
fn a_feature_this_version_reads_wrongly_is_kept_whole() {
    // A kind this build has, in a shape it doesn't: the feature can't read, and is not guessed at.
    let mut file = saved(&design());
    file["format"] = json!(newer());
    file["features"][1]["operation"] = json!("weave");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(matches!(&opened.features[1].kind, FeatureKind::NewerFileFeature { raw } if raw.kind() == "extrude"));
    assert!(built(&opened).1[1].as_deref().unwrap().contains("newer SolidCraft"));
    assert_eq!(saved(&opened)["features"][1], file["features"][1]);
}

#[test]
fn what_truly_cant_be_read_says_why() {
    for (text, says) in [
        ("not json", "not a SolidCraft design: expected"),
        ("", "not a SolidCraft design: EOF while parsing"),
        ("{\"format\":\"solidcraft/70\",\"name\":\"cut sho", "not a SolidCraft design: EOF while parsing"),
        // Cut short after a value the typed budget read already refuses (`null` and `3` are no render):
        // still a text that ends early, not a refusal of the resource budgets.
        ("{\"render\":null", "not a SolidCraft design: EOF while parsing"),
        ("{\"render\":3", "not a SolidCraft design: EOF while parsing"),
        ("{\"format\":\"solidcraft/0\",\"name\":\"x\"}", "format 0"),
        ("{\"format\":\"someone-else/9\"}", "not a SolidCraft design (format `someone-else/9`)"),
    ] {
        let why = Document::from_json(text).unwrap_err().to_string();
        assert!(why.contains(says) && !why.contains("admission"), "{text}: {why}");
    }
    // Two features of one id are damage whatever build saved them.
    let mut file = saved(&design());
    file["format"] = json!(newer());
    let same = file["features"][0].clone();
    file["features"].as_array_mut().unwrap().push(same);
    let why = Document::from_json(&file.to_string()).unwrap_err().to_string();
    assert!(why.contains(&format!("format {}", FORMAT + 1)) && why.contains("can't read it") && why.contains("damaged"), "{why}");
}

#[test]
fn a_file_this_build_fully_knows_is_not_flagged_and_damage_is_still_refused() {
    assert!(Document::from_json(&design().to_json()).unwrap().newer_file.is_none());
    assert_eq!(DESIGN.newer(FORMAT, None), None);
    let mut file = saved(&design());
    file["features"][1]["type"] = json!("gyroid_lattice");
    assert!(Document::from_json(&file.to_string()).is_err(), "of this build's own format, that is damage");
}

/// An equation's record names its curve, not an id: what a newer build wrote on one curve's
/// record goes back to that curve's, wherever editing moves it in the list.
#[test]
fn an_unknown_equation_field_stays_with_its_curve_when_the_list_moves() {
    use cad_values::Vec3;
    use solidcraft_sketch::{Coordinates, EquationCurve, Sketch};
    let equation_in = |coordinates: Coordinates, z: &str| EquationCurve {
        curve: String::new(),
        x: Some("t".into()),
        y: "t".into(),
        z: Some(z.into()),
        start: "0".into(),
        end: "1".into(),
        tolerance: 0.001,
        variable_unit: Default::default(),
        radians_trig: false,
        units: None,
        coordinates,
    };
    let at = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)];
    // A short list is looked through and a long one is indexed: both find the curve, in the
    // record's `degrees` wrapper and in the `polar` one of other coordinates (#35574).
    let cases = [(Coordinates::Cartesian, "degrees"), (Coordinates::Spherical, "polar")];
    for ((coordinates, tag), others) in cases.into_iter().flat_map(|case| [(case, 0), (case, 20)]) {
        let equation = |z: &str| equation_in(coordinates, z);
        let mut sketch = Sketch::new();
        let first = sketch.add_equation_wire(&at, equation("t")).unwrap();
        let second = sketch.add_equation_wire(&at, equation("2 * t")).unwrap();
        for _ in 0..others {
            sketch.add_equation_wire(&at, equation("t")).unwrap();
        }
        let mut d = Document::new("Curves");
        d.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Base")).unwrap();
        let mut file = saved(&d);
        file["format_pending"] = json!(["a-later-change"]);
        file["features"][0]["sketch"]["equations"][0][tag]["later"] = json!("in");
        let mut opened = Document::from_json(&file.to_string()).unwrap();

        let later = |opened: &Document| -> Vec<(String, Value)> {
            let again = saved(opened);
            again["features"][0]["sketch"]["equations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| [&first, &second].iter().any(|id| e[tag]["curve"] == id.as_str()) || !e[tag]["later"].is_null())
                .map(|e| (e[tag]["curve"].as_str().unwrap().to_string(), e[tag]["later"].clone()))
                .collect()
        };
        let FeatureKind::Sketch { sketch, .. } = &mut opened.features[0].kind else { panic!("a sketch") };
        sketch.replace_equation_wire(&first, &at, equation("3 * t")).unwrap();
        assert_eq!(later(&opened), [(second.clone(), Value::Null), (first.clone(), json!("in"))], "{tag}, {others} other curves");

        // Another curve makes the list longer; the field is still written, on the same curve.
        let FeatureKind::Sketch { sketch, .. } = &mut opened.features[0].kind else { panic!("a sketch") };
        sketch.add_equation_wire(&at, equation("t")).unwrap();
        assert_eq!(later(&opened), [(second, Value::Null), (first, json!("in"))], "{tag}, {others} other curves");
    }
}

/// Two parts on three joints, a motion link and a study on the last two, as a newer build wrote
/// them: `Hinge2` is of a kind this version doesn't know.
fn with_unknown_joint() -> Value {
    let mut d = design();
    let parts: Vec<u64> = ["Arm", "Base"].iter().map(|name| d.add_component(Some(name), 0).unwrap()).collect();
    let on: Vec<u64> = parts.iter().map(|part| d.occurrence_of(*part).unwrap().id).collect();
    let side = |occurrence: u64| json!({"occurrence": occurrence, "snap": {"type": "point", "point": [0, 0, 0]}});
    let ids: Vec<u64> = (0..5).map(|_| d.allocate_id().unwrap()).collect();
    let joint = |i: usize, name: &str, kind: &str| json!({"id": ids[i], "name": name, "kind": kind, "a": side(on[0]), "b": side(on[1])});
    let mut file = saved(&d);
    file["format"] = json!(newer());
    file["format_pending"] = json!(["a-later-change"]);
    file["assembly"] = json!({
        "joints": [joint(0, "Hinge1", "revolute"), joint(1, "Hinge2", "magnetic"), joint(2, "Hinge3", "revolute")],
        "links": [{"a": ids[0], "b": ids[2], "ratio": 2.0}, {"a": ids[0], "b": ids[1], "ratio": 3.0}],
        "studies": [
            {"id": ids[3], "name": "Swing", "steps": 10, "keys": [{"joint": ids[0], "points": [[0.0, 0.0]]}]},
            {"id": ids[4], "name": "Pull", "steps": 10, "keys": [{"joint": ids[1], "points": [[0.0, 0.0]]}]},
        ],
    });
    file
}

/// The ids of the saved joints and studies, and the saved links' ratios, in no order.
fn saved_assembly(v: &Value) -> [Vec<String>; 3] {
    [("joints", "name"), ("studies", "name"), ("links", "ratio")].map(|(list, key)| {
        let mut all: Vec<String> = v["assembly"][list].as_array().into_iter().flatten().map(|x| x[key].to_string()).collect();
        all.sort();
        all
    })
}

#[test]
fn a_long_name_of_a_joint_left_out_is_cut_in_the_notice_and_kept_in_the_file() {
    let mut file = with_unknown_joint();
    let long = "Hängelager".repeat(10_000);
    file["assembly"]["joints"][1]["name"] = json!(long);
    file["assembly"]["studies"][1]["name"] = json!(long);
    let link = file["assembly"]["links"][1].clone();
    file["assembly"]["links"].as_array_mut().unwrap().extend(vec![link; 200]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    let said = &opened.newer_file.as_ref().unwrap().not_understood;
    let cut = format!("{}…", "Hängelager".repeat(6));
    assert!(said.iter().any(|what| what.starts_with(&format!("joint `{cut}` ("))), "{}", said.len());
    assert!(said.contains(&format!("motion study `{cut}` (it uses joint `{cut}`)")));
    assert_eq!(said.iter().filter(|what| **what == format!("a motion link (it uses joint `{cut}`)")).count(), 201);
    assert!(said.iter().map(String::len).sum::<usize>() < 100_000);
    assert_eq!(saved_assembly(&saved(&opened)), saved_assembly(&file), "whole in the file");
}

#[test]
fn a_joint_that_doesnt_read_leaves_the_others_and_is_kept_through_an_edit() {
    let file = with_unknown_joint();
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    let names = |d: &Document| d.assembly.joints.iter().map(|j| j.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&opened), ["Hinge1", "Hinge3"]);
    assert_eq!(opened.assembly.links.len(), 1, "the link on the joint left out is left out with it");
    assert_eq!(opened.assembly.studies.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Swing"]);
    let said = &opened.newer_file.as_ref().unwrap().not_understood;
    assert!(said.iter().any(|what| what.starts_with("joint `Hinge2` (unknown variant `magnetic`")), "{said:?}");
    assert!(said.iter().any(|what| what == "a motion link (it uses joint `Hinge2`)"), "{said:?}");
    assert!(said.iter().any(|what| what == "motion study `Pull` (it uses joint `Hinge2`)"), "{said:?}");
    assert!(!said.iter().any(|what| what.contains("section `assembly`")), "{said:?}");
    assert_eq!(saved_assembly(&saved(&opened)), saved_assembly(&file));
    assert_eq!(opened.joint_names().into_iter().collect::<Vec<_>>(), ["Hinge1", "Hinge2", "Hinge3"], "no new joint is named like it");
    // A joint made here doesn't cost the one left out, nor take its id.
    let mut made = opened.assembly.joints[0].clone();
    made.id = opened.allocate_id().unwrap();
    made.name = "Hinge4".into();
    opened.assembly.joints.push(made);
    assert!(crate::newer_file::not_kept(&opened).is_empty());
    let after = saved(&opened);
    let all = after["assembly"]["joints"].as_array().unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all.iter().map(|j| j["id"].as_u64().unwrap()).collect::<std::collections::BTreeSet<_>>().len(), 4);
    let (before, kept) = (&file["assembly"]["joints"][1], all.iter().find(|j| j["name"] == "Hinge2").unwrap());
    assert_eq!(kept, before, "as it came");
    assert_eq!(names(&Document::from_json(&after.to_string()).unwrap()), ["Hinge1", "Hinge3", "Hinge4"]);
}

#[test]
fn a_joint_left_out_takes_no_id_that_is_given_out_again() {
    let mut file = with_unknown_joint();
    file["assembly"]["joints"][1]["id"] = json!(5_000);
    file["assembly"].as_object_mut().unwrap().retain(|key, _| key == "joints");
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.allocate_id().unwrap() > 5_000);
    // Nor is it given to what gets its id while the file is read: a component placed nowhere.
    file["next_id"] = json!(5_000);
    file["occurrences"].as_array_mut().unwrap().pop();
    file["assembly"]["joints"].as_array_mut().unwrap().retain(|joint| joint["id"] == 5_000);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.occurrences.len(), 2, "the component is placed again");
    assert!(opened.occurrences.iter().all(|o| o.id != 5_000), "{:?}", opened.occurrences);
}

#[test]
fn a_record_left_out_doesnt_go_back_without_an_occurrence_it_names() {
    let side = |occurrence: u64, inside: &[u64]| json!({"occurrence": occurrence, "inside": inside});
    for (list, record) in [
        ("joints", json!({"a": side(1, &[9]), "b": side(0, &[])})),
        ("origins", json!({"origin": side(1, &[9])})),
        ("traces", json!({"occurrence": [1], "point": side(1, &[9])})),
        ("contact_sets", json!({"occurrences": [1, 9]})),
        ("intended_contacts", json!({"a": {"occurrence": 1}, "b": {"occurrence": 9}})),
        ("exploded", json!({"moves": [[1, [0, 0, 0]], [9, [0, 0, 0]]]})),
        ("rigid_groups", json!({"members": [1, 9]})),
        ("mirrors", json!({"occurrence": 9, "source": 1})),
    ] {
        let newer = crate::format::Newer { format: FORMAT + 1, reads_up_to: FORMAT, unknown_changes: Vec::new() };
        let mut kept = crate::newer_file::newer_file(&newer);
        kept.keep_within("assembly", list, record, list.into());
        for (there, back) in [(json!([{"id": 1}, {"id": 9}]), 1), (json!([{"id": 1}]), 0)] {
            let mut value = json!({"occurrences": there});
            let lost = crate::newer_file::restore_left_out(&kept, &mut value);
            assert_eq!(value["assembly"][list].as_array().map_or(0, Vec::len), back, "{list} with {there}");
            assert_eq!(lost.len(), 1 - back, "{list} with {there}: {lost:?}");
        }
    }
}

#[test]
fn a_joint_left_out_goes_with_the_part_it_was_on() {
    let mut opened = Document::from_json(&with_unknown_joint().to_string()).unwrap();
    let gone = opened.assembly.joints[0].b.occurrence;
    opened.occurrences.retain(|o| o.id != gone);
    opened.assembly = Default::default();
    let lost = crate::newer_file::not_kept(&opened);
    assert!(lost.iter().any(|what| what.contains("Hinge2") && what.contains("deleted here")), "{lost:?}");
    assert_eq!(saved_assembly(&saved(&opened)), [const { Vec::<String>::new() }; 3]);
}

#[test]
fn an_assembly_that_doesnt_read_without_its_unknown_records_is_left_out_whole() {
    let mut file = with_unknown_joint();
    file["assembly"]["contact_enabled"] = json!("in a later way");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.assembly.joints.is_empty());
    let said = &opened.newer_file.as_ref().unwrap().not_understood;
    assert!(said.iter().any(|what| what.contains("section `assembly`")), "{said:?}");
    assert_eq!(saved(&opened)["assembly"], file["assembly"]);
}
