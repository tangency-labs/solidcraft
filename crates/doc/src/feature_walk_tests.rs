//! Golden records of what the walks over a feature report, for every variant (and every fillet
//! style, pattern, hole and construction definition):
//! - expressions: `inputs` (label, expression, kind, in order: the order names the `dN`
//!   parameters) and `expressions` (every expression, placement points included). Each
//!   expression field holds its own name, so a moved, missing or relabelled input shows;
//! - references: the sketches a feature is built from, and the fields `remap_refs` and
//!   `remap_bodies` rewrite when everything is copied under new ids and names;
//! - geometry: the fields `transform_geometry` moves, the face points, the profile selections and
//!   the placement point.
//!
//! The records live in `feature_walk_tests/*.txt`; to record an intended change, run the tests
//! with `FEATURE_WALK_BLESS=1`.

mod fixtures;

use std::collections::BTreeMap;

use fixtures::{changed, fixtures, with_points, with_refs};

use crate::FeatureKind;

/// Per fixture: its inputs, one per line (`label = expression (kind)`), then every expression.
fn record() -> String {
    let mut out = String::new();
    for (name, v) in fixtures() {
        let kind: FeatureKind = serde_json::from_value(v).unwrap_or_else(|e| panic!("{name}: {e}"));
        out += &format!("{name}\n");
        let inputs = kind.inputs();
        if !inputs.is_empty() {
            out += "  inputs:\n";
            for (label, e, k) in inputs {
                out += &format!("    {label} = {e} ({k:?})\n");
            }
        }
        let expressions = kind.expressions();
        if !expressions.is_empty() {
            out += &format!("  expressions: {}\n", expressions.join(", "));
        }
    }
    out
}

/// Per fixture: the sketches it is built from, and the fields that copying with every sketch,
/// feature and body renamed rewrites (`remap_refs`: sketches and features; `remap_bodies`).
fn ref_record() -> String {
    let sketches: BTreeMap<u64, u64> = (1..=8).map(|i| (i, i + 100)).collect();
    let names = BTreeMap::from([("F".to_string(), "F2".to_string())]);
    let bodies = BTreeMap::from([("B".to_string(), "B2".to_string())]);
    let mut out = String::new();
    for (name, v) in fixtures() {
        let kind: FeatureKind = serde_json::from_value(with_refs(name, v)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let before = serde_json::to_value(&kind).unwrap();
        let mut refs = kind.clone();
        refs.remap_refs(&sketches, &names);
        let mut by_refs = Vec::new();
        changed(&before, &serde_json::to_value(&refs).unwrap(), "", &mut by_refs);
        let mut body = kind.clone();
        body.remap_bodies(&bodies);
        let mut by_bodies = Vec::new();
        changed(&before, &serde_json::to_value(&body).unwrap(), "", &mut by_bodies);
        out += &format!("{name}\n");
        let sketches = kind.input_sketches();
        if !sketches.is_empty() {
            out += &format!("  sketches: {sketches:?}\n");
        }
        if !by_refs.is_empty() {
            out += &format!("  remap_refs: {}\n", by_refs.join(", "));
        }
        if !by_bodies.is_empty() {
            out += &format!("  remap_bodies: {}\n", by_bodies.join(", "));
        }
    }
    out
}

/// A variant with a field that refers to a sketch (a `SketchId`, sketch points or loft
/// sections) must report it from `input_sketches`, or deleting the sketch leaves the feature
/// broken. New variants are caught by the walk's exhaustive match; this catches a
/// sketch field added to an existing variant (its fixture has to set it).
/// Per fixture (with every reference and position set): the fields `transform_geometry` changes
/// under a turn and a shift (every point, direction and plane it maps), the face points that name
/// faces, the profile selections with their sketches, and a primitive's placement point.
fn geometry_record() -> String {
    // x → y → z → x, then (1, 2, 3): every point and every direction of the fixtures changes.
    let m = [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [1.0, 2.0, 3.0, 1.0]];
    let mut out = String::new();
    for (name, v) in fixtures() {
        let kind: FeatureKind = serde_json::from_value(with_points(name, with_refs(name, v))).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut moved = kind.clone();
        moved.transform_geometry(&m);
        let mut paths = Vec::new();
        changed(&serde_json::to_value(&kind).unwrap(), &serde_json::to_value(&moved).unwrap(), "", &mut paths);
        out += &format!("{name}\n");
        if !paths.is_empty() {
            out += &format!("  moves: {}\n", paths.join(", "));
        }
        let faces: Vec<String> = kind.face_points().iter().map(|p| format!("[{}, {}, {}]", p.x, p.y, p.z)).collect();
        if !faces.is_empty() {
            out += &format!("  face points: {}\n", faces.join(", "));
        }
        let profiles: Vec<String> = kind
            .profile_sels()
            .iter()
            .map(|(sketch, sel)| format!("{sketch} {}", serde_json::to_value(sel).unwrap()["type"].as_str().unwrap_or("?")))
            .collect();
        if !profiles.is_empty() {
            out += &format!("  profiles: {}\n", profiles.join(", "));
        }
        if let Some(p) = kind.point_expr() {
            out += &format!("  placement: {}\n", p.iter().map(|e| e.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    out
}

/// Compares `got` with the golden file `name` in `feature_walk_tests/`, line by line. With
/// `FEATURE_WALK_BLESS` set it rewrites the file instead, for an intended change (say why in the
/// pull request).
fn check_golden(name: &str, want: &str, got: &str) {
    if std::env::var_os("FEATURE_WALK_BLESS").is_some() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/feature_walk_tests").join(name);
        std::fs::write(&path, got).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return;
    }
    for (line, (want, got)) in want.lines().zip(got.lines()).enumerate() {
        assert_eq!(want, got, "{name} line {}; rerun with FEATURE_WALK_BLESS=1 if the change is intended", line + 1);
    }
    assert_eq!(want.lines().count(), got.lines().count(), "{name}: the record has a different number of lines");
}

/// Recorded from the hand-written `inputs_mut` and `expressions` the walk replaced.
const GOLDEN_EXPRS: &str = include_str!("feature_walk_tests/golden_exprs.txt");

/// Recorded from the hand-written `transform_geometry`, `face_points`, `profile_sels` and
/// `point_expr` the walk replaced.
const GOLDEN_GEOMETRY: &str = include_str!("feature_walk_tests/golden_geometry.txt");

/// Recorded from the hand-written `input_sketches`, `remap_refs` and `remap_bodies` the walk
/// replaced, with two fixes: a coil's `targets` and a surface trim's plane are remapped too.
const GOLDEN_REFS: &str = include_str!("feature_walk_tests/golden_refs.txt");

#[test]
fn input_sketches_lists_every_variant_with_a_sketch_field() {
    let src = include_str!("document.rs").replace("\r\n", "\n");
    let body = src.split("pub enum FeatureKind {").nth(1).and_then(|s| s.split("\n}\n").next()).unwrap();
    let mut with_sketch = Vec::new();
    let mut variant = String::new();
    for line in body.lines() {
        let t = line.trim();
        if line.starts_with("    ") && !line.starts_with("     ") && t.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            variant = t.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
            continue;
        }
        let Some((_, ty)) = t.strip_prefix("pub ").unwrap_or(t).split_once(':') else { continue };
        let refers = ty.contains("SketchId") || ty.contains("SketchPoints") || ty.contains("LoftSection");
        if refers && !t.starts_with("//") && !with_sketch.contains(&variant) {
            with_sketch.push(variant.clone());
        }
    }
    assert!(with_sketch.len() >= 10, "the FeatureKind parse found too few sketch users: {with_sketch:?}");
    for v in with_sketch {
        let uses = fixtures().into_iter().filter(|(_, f)| f["type"].as_str().unwrap().replace('_', "") == v).any(|(name, f)| {
            let kind: FeatureKind = serde_json::from_value(with_refs(name, f)).unwrap();
            !kind.input_sketches().is_empty()
        });
        assert!(uses, "FeatureKind::{v} has a sketch field but input_sketches reports no sketch for its fixtures");
    }
}

#[test]
fn geometry_matches_the_golden_record() {
    check_golden("golden_geometry.txt", GOLDEN_GEOMETRY, &geometry_record());
}

#[test]
fn references_match_the_golden_record() {
    check_golden("golden_refs.txt", GOLDEN_REFS, &ref_record());
}

/// #31340: a face pick that keeps the body it was picked on (a split body's cut face, whose
/// name both halves hold) names that body as a reference, so a copy and a rename rewrite it
/// with the body; a face pick without one has no body to rewrite.
#[test]
fn a_face_picks_body_is_remapped_with_the_body() {
    use crate::construct::GeoRef;
    let face = |body: Option<&str>| {
        Box::new(GeoRef::Face {
            at: cad_values::Vec3::new(10.0, 20.0, 5.0),
            name: Some("F2:section".into()),
            body: body.map(|b| crate::BodyName(b.into())),
        })
    };
    let mut kind = FeatureKind::ConstructionPlane {
        plane: crate::PlaneRef::Midplane { a: face(Some("Body1 (1)")), b: face(None), old_frame: false, other_bisector: false },
    };
    kind.remap_bodies(&BTreeMap::from([("Body1 (1)".into(), "Body1 (2)".into()), ("Other".into(), "Other (1)".into())]));
    let FeatureKind::ConstructionPlane { plane: crate::PlaneRef::Midplane { a, b, .. } } = &kind else { panic!("a midplane") };
    assert!(matches!(&**a, GeoRef::Face { body: Some(on), .. } if *on == "Body1 (2)"), "{a:?}");
    assert!(matches!(&**b, GeoRef::Face { body: None, .. }), "{b:?}");
}

/// A whole-sheet cutter is a body reference, not a face pick. Copies and renames must
/// rewrite that reference, and older face-tool designs must keep their saved shape.
#[test]
fn surface_trim_whole_sheet_tool_is_remapped_without_a_face_pick() {
    use serde_json::json;

    let definition = json!({"type": "surface_trim", "body": "Target", "plane": {"type": "origin", "name": "XY"},
        "tool_body": "Cutter", "keep": [2, 1, 0]});
    let mut kind: FeatureKind = serde_json::from_value(definition.clone()).unwrap();
    assert_eq!(serde_json::to_value(&kind).unwrap()["tool_body"], "Cutter");
    assert!(kind.face_points().is_empty());
    kind.remap_bodies(&BTreeMap::from([("Cutter".into(), "Renamed cutter".into()), ("Target".into(), "Copied target".into())]));
    let remapped = serde_json::to_value(&kind).unwrap();
    assert_eq!(remapped["tool_body"], "Renamed cutter");
    assert_eq!(remapped["body"], "Copied target");
    assert!(remapped.get("tool").is_none());

    let mut legacy = definition;
    legacy.as_object_mut().unwrap().remove("tool_body");
    legacy["tool"] = json!({"body": "Cutter", "point": [0, 3, 0]});
    let legacy: FeatureKind = serde_json::from_value(legacy).unwrap();
    let saved = serde_json::to_value(legacy).unwrap();
    assert_eq!(saved["tool"], json!({"body": "Cutter", "point": [0.0, 3.0, 0.0]}));
    assert!(saved.get("tool_body").is_none());
}

#[test]
fn construction_ids_follow_copies_in_every_definition() {
    use crate::walk::{Ref, Walk};
    use serde_json::json;

    // Construction references are kept by id (#1134, #28953): a copy maps them through its id map.
    let axis = json!({"type": "axis", "feature": 5});
    let point = json!({"type": "construct_point", "feature": 5});
    let plane = json!({"type": "plane", "plane": {"type": "construction", "feature": 7}});
    let definitions = [
        json!({"type": "construction_axis", "def": {"type": "through_face", "face": axis}}),
        json!({"type": "construction_axis", "def": {"type": "normal_to_face", "face": plane, "point": point}}),
        json!({"type": "construction_axis", "def": {"type": "two_planes", "a": plane, "b": plane}}),
        json!({"type": "construction_axis", "def": {"type": "two_points", "a": point, "b": point}}),
        json!({"type": "construction_axis", "def": {"type": "edge", "edge": axis}}),
        json!({"type": "construction_point", "def": {"type": "at", "point": point}}),
        json!({"type": "construction_point", "def": {"type": "two_edges", "a": axis, "b": axis}}),
        json!({"type": "construction_point", "def": {"type": "three_planes", "a": plane, "b": plane, "c": plane}}),
        json!({"type": "construction_point", "def": {"type": "center", "of": axis}}),
        json!({"type": "construction_point", "def": {"type": "edge_and_plane", "edge": axis, "plane": plane}}),
        json!({"type": "construction_point", "def": {"type": "along_path", "path": axis, "t": "0.5"}}),
    ];
    let planes = [
        json!({"type": "midplane", "a": plane, "b": plane}),
        json!({"type": "two_edges", "a": axis, "b": axis}),
        json!({"type": "axis_point", "axis": axis, "point": point}),
        json!({"type": "three_points", "a": point, "b": point, "c": point}),
        json!({"type": "tangent", "face": plane, "at": [0, 0, 0], "point": point}),
        json!({"type": "along_path", "path": axis, "t": "0.5"}),
        json!({"type": "perpendicular", "plane": plane, "line": axis}),
    ];
    let wrapped = planes.into_iter().map(|plane| {
        json!({"type": "construction_plane", "plane": {"type": "flipped", "base": {
            "type": "offset", "distance": "10", "base": {"type": "at_angle", "angle": "20 deg",
            "axis_origin": [0, 0, 0], "axis_dir": [1, 0, 0], "base": plane}}}})
    });
    let ids = BTreeMap::from([(5, 6), (6, 9)]);
    for definition in definitions.into_iter().chain(wrapped) {
        let mut kind: FeatureKind = serde_json::from_value(definition.clone()).unwrap();
        let expected_count = definition.to_string().matches("\"feature\":5").count();
        let mut seen = 0;
        kind.walk_refs(&mut |r| {
            if let Ref::Feature(id) = r
                && id.0 == 5
            {
                seen += 1;
            }
        });
        assert_eq!(seen, expected_count, "{definition}");
        kind.remap_refs(&ids, &BTreeMap::new());
        let expected: serde_json::Value = serde_json::from_str(&definition.to_string().replace("\"feature\":5", "\"feature\":6")).unwrap();
        assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::to_value(serde_json::from_value::<FeatureKind>(expected).unwrap()).unwrap());
    }
}

#[test]
fn construction_reference_walk_keeps_its_depth_limit_across_geometry() {
    use crate::construct::GeoRef;
    use crate::walk::{Ref, Walk};

    let mut plane = crate::PlaneRef::Construction { feature: crate::FeatureId(7), placement: None };
    for _ in 0..80 {
        plane = crate::PlaneRef::Perpendicular {
            plane: Box::new(GeoRef::Plane { plane }),
            line: Box::new(GeoRef::Axis { feature: crate::FeatureId(9) }),
        };
    }
    let mut seen = Vec::new();
    plane.walk_refs(&mut |r| {
        if let Ref::Feature(id) = r
            && id.0 == 9
        {
            seen.push(id.0);
        }
    });
    assert!(!seen.is_empty() && seen.len() < 64);
    let mut changed = 0;
    plane.walk_refs_mut(&mut |r| {
        if let Ref::Feature(id) = r
            && id.0 == 9
        {
            *id = crate::FeatureId(10);
            changed += 1;
        }
    });
    assert_eq!(changed, seen.len());
}

/// A pick holds a sketch's point or curve by its id, or a face, edge or vertex by its name, inside
/// the definition, where neither `input_sketches` nor the feature's own names list it.
/// `picks_named` finds both through every nesting, leaves alone what names something else, and
/// counts a pick nested too deep to read.
#[test]
fn picks_on_sketch_geometry_or_a_named_face_are_found_inside_the_definition() {
    use crate::construct::GeoRef;
    use serde_json::json;

    let curve = json!({"type": "sketch_curve", "sketch": 3, "curve": "l60"});
    let point = json!({"type": "sketch_point", "sketch": 3, "point": "p540"});
    let edge = json!({"type": "edge", "at": [0, 0, 0], "name": "F4:side:l60|F4:start"});
    let vertex = json!({"type": "vertex", "at": [0, 0, 0], "edges": ["F4:side:l60|F4:top", "F4:side:s60|F4:top"]});
    let top = json!({"type": "face", "at": [0, 0, 20], "name": "F4:top"});
    let through = json!({"type": "plane", "plane": {"type": "through_point", "base": {"type": "origin", "name": "XY"}, "point": point}});
    let found = [
        json!({"type": "construction_axis", "def": {"type": "edge", "edge": curve}}),
        json!({"type": "construction_axis", "def": {"type": "edge", "edge": edge}}),
        json!({"type": "construction_axis", "def": {"type": "normal_to_face", "face": top, "point": point}}),
        json!({"type": "construction_point", "def": {"type": "at", "point": point}}),
        json!({"type": "construction_point", "def": {"type": "at", "point": vertex}}),
        json!({"type": "construction_point", "def": {"type": "center", "of": {"type": "snap", "of": curve, "kind": "middle", "at": [0, 0, 0]}}}),
        json!({"type": "construction_plane", "plane": {"type": "flipped", "base": {
            "type": "offset", "distance": "10", "base": {"type": "along_path", "path": curve, "t": "0.5"}}}}),
        json!({"type": "construction_plane", "plane": {"type": "midplane", "a": top, "b": through}}),
        json!({"type": "construction_plane", "plane": {"type": "tangent", "face": top, "at": [0, 0, 20], "point": point}}),
    ];
    let other_curve = json!({"type": "sketch_curve", "sketch": 5, "curve": "l60"});
    let left = [
        json!({"type": "construction_axis", "def": {"type": "normal_to_face", "face": top, "point": {"type": "point", "p": [5, 0, 20]}}}),
        json!({"type": "construction_axis", "def": {"type": "edge", "edge": other_curve}}),
        json!({"type": "construction_plane", "plane": {"type": "perpendicular", "plane": {"type": "sketch_plane", "sketch": 3}, "line": other_curve}}),
        json!({"type": "construction_plane", "plane": {"type": "offset", "distance": "5", "base": {"type": "sketch", "sketch": 3}}}),
    ];
    let picks = |definition: &serde_json::Value| {
        let kind: FeatureKind = serde_json::from_value(definition.clone()).unwrap_or_else(|e| panic!("{definition}: {e}"));
        kind.picks_named(3, "F4:side")
    };
    for definition in &found {
        assert!(picks(definition), "{definition}");
    }
    for definition in &left {
        assert!(!picks(definition), "{definition}");
    }

    // Nothing in this nest names the sketch or the face: 20 deep it is read, 80 deep it is not.
    let nested = |depth: usize| {
        let mut plane = crate::PlaneRef::Construction { feature: crate::FeatureId(7), placement: None };
        for _ in 0..depth {
            plane = crate::PlaneRef::Perpendicular {
                plane: Box::new(GeoRef::Plane { plane }),
                line: Box::new(GeoRef::Axis { feature: crate::FeatureId(9) }),
            };
        }
        FeatureKind::ConstructionPlane { plane }.picks_named(3, "F4:side")
    };
    assert!(!nested(20));
    assert!(nested(80));
}

#[test]
fn inputs_and_expressions_match_the_golden_record() {
    check_golden("golden_exprs.txt", GOLDEN_EXPRS, &record());
}

#[test]
fn the_record_covers_every_variant() {
    let src = include_str!("document.rs").replace("\r\n", "\n");
    let body = src.split("pub enum FeatureKind {").nth(1).and_then(|s| s.split("\n}\n").next()).unwrap();
    let names: Vec<String> = fixtures().into_iter().map(|(_, v)| v["type"].as_str().unwrap().replace('_', "")).collect();
    for line in body.lines().filter(|l| l.starts_with("    ") && !l.starts_with("     ")) {
        let t = line.trim();
        if t.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            let variant = t.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
            assert!(names.contains(&variant), "FeatureKind::{t} has no fixture in feature_walk_tests");
        }
    }
}

/// A conversion's first face is a face pick with bends or without (#6748): it gets a persistent
/// name and follows its face as the model changes, like the faces picked after it. `main` walked
/// it as a bare position when no bends were given, from the flat model's plate conversion.
#[test]
fn a_conversion_without_bends_still_picks_its_first_face() {
    let o = serde_json::json!([1.0, 2.0, 3.0]);
    for bends in [serde_json::json!([]), serde_json::json!([[4.0, 5.0, 6.0]])] {
        let v = serde_json::json!({"type": "sheet_convert", "body": "B", "face": o, "faces": [o], "bends": bends});
        let kind: FeatureKind = serde_json::from_value(v).unwrap();
        assert_eq!(kind.face_points().len(), 2, "bends {bends}: both picked faces are face picks");
    }
}

/// An Edit Face's displacements are vectors in its body's frame: moved into a turned frame, they
/// turn with it as its face pick moves, and the frame's shift does not move them.
#[test]
fn an_edit_faces_displacements_turn_with_its_frame() {
    let v = serde_json::json!({"type": "edit_face", "body": "B", "face": [1.0, 2.0, 3.0],
        "field": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}, "knots": {"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 1.0, 1.0]},
            "vectors": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 2.0, 0.0]]},
        "made_on": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}}});
    let mut kind: FeatureKind = serde_json::from_value(v).unwrap();
    // A quarter turn about X (y to z, z to -y), shifted by (5, 6, 7).
    let quarter = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
    kind.transform_geometry(&quarter);
    let FeatureKind::EditFace { face, field, .. } = &kind else { panic!("not an Edit Face") };
    let want = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 2.0]];
    for (got, want) in field.vectors.iter().zip(want) {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12), "{got:?}, want {want:?}");
    }
    let pick = [face.0.x, face.0.y, face.0.z];
    assert!(pick.iter().zip([6.0, 3.0, 9.0]).all(|(g, w)| (g - w).abs() < 1e-12), "the pick moves with the frame: {pick:?}");
}

/// A Morph's projection direction is a direction of the model: moved into a turned frame (a
/// component placed turned, or made while one is active), it turns with the bodies it projects,
/// and the frame's shift does not move it. A mirror reverses it across the mirror plane.
#[test]
fn a_morphs_projection_direction_turns_with_its_frame() {
    let v = serde_json::json!({"type": "surface_morph", "body": "B", "base": "B", "control": "B",
        "projection": {"kind": "direction", "dir": [1.0, 0.0, 0.0]}, "scale": "1", "tolerance": "0.01 mm"});
    let turned = |m: crate::Mat| -> Vec<f64> {
        let mut kind: FeatureKind = serde_json::from_value(v.clone()).unwrap();
        kind.transform_geometry(&m);
        let saved = serde_json::to_value(&kind).unwrap();
        saved["projection"]["dir"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect()
    };
    let near = |got: &[f64], want: [f64; 3]| got.len() == 3 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12);
    // A quarter turn about Z, then a shift of (5, 6, 7): x goes to y, and the shift is ignored.
    let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
    let got = turned(quarter);
    assert!(near(&got, [0.0, 1.0, 0.0]), "quarter turn: {got:?}, want (0, 1, 0)");
    // A mirror in the plane x = 0 reverses it.
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let got = turned(mirror);
    assert!(near(&got, [-1.0, 0.0, 0.0]), "mirror: {got:?}, want (-1, 0, 0)");
}

/// #42539: the body supplies the frame for every Edit Face number. Quarter turns map
/// (x,y,z) to (-y,x,z), (y,-x,z), (x,-z,y) or (x,z,-y); only the pick takes the shift.
#[test]
fn move_features_keeps_edit_face_geometry_in_the_bodys_frame() {
    let value = serde_json::json!({"type": "edit_face", "body": "B", "face": [1, 2, 3],
        "field": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2},
            "knots": {"u": [0, 0, 1, 1], "v": [0, 0, 1, 1]}, "vectors": [[2, 3, 4], [2, 3, 4], [2, 3, 4], [2, 3, 4]]},
        "made_on": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}},
        "driven": [{"points": [{"at": [1, 1]}], "by": ["2", "3", "4"]}]});
    let original: FeatureKind = serde_json::from_value(value).unwrap();
    let cases = [
        ("Z+90", [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]], [3.0, 7.0, 10.0], [-3.0, 2.0, 4.0]),
        ("Z-90", [[0.0, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]], [7.0, 5.0, 10.0], [3.0, -2.0, 4.0]),
        ("X+90", [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]], [6.0, 3.0, 9.0], [2.0, -4.0, 3.0]),
        ("X-90", [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]], [6.0, 9.0, 5.0], [2.0, 4.0, -3.0]),
        ("shift", [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]], [6.0, 8.0, 10.0], [2.0, 3.0, 4.0]),
    ];
    for (label, delta, pick, vector) in cases {
        for (feature_moves, body_moves) in [(true, false), (false, true), (true, true)] {
            let mut kind = original.clone();
            assert!(kind.keeps_picks_on_bodies());
            assert_eq!(kind.bodies_picked_on(), ["B"]);
            kind.transform_geometry_with_bodies(if feature_moves { &delta } else { &crate::IDENTITY }, &|body| {
                if body == "B" && body_moves { Some(delta) } else { None }
            });
            if !body_moves {
                assert_eq!(kind, original, "{label}: moving only the feature keeps even its expressions verbatim");
                continue;
            }
            let FeatureKind::EditFace { face, field, driven, .. } = kind else { panic!("not an Edit Face") };
            assert_eq!([face.0.x, face.0.y, face.0.z], pick, "{label}");
            assert_eq!(field.vectors, vec![vector; 4], "{label}");
            let by: Vec<f64> = driven[0].by.iter().map(|e| e.parse().unwrap()).collect();
            assert_eq!(by, vector, "{label}: driven displacement");
        }
    }
}

/// Origin planes here evaluate as body-local XY too. At Z=5, a quarter turn about X
/// followed by (5,6,7) puts the origin at (5,1,7), normal -Y. Split's trim planes
/// and its tool picks deliberately use different frames and must not follow that turn.
#[test]
fn move_features_keeps_draft_and_split_planes_with_their_owners() {
    use solidcraft_geom::{PlaneGeom as _, Vec3Geom as _};

    let plane = serde_json::json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "5 mm"});
    let trim = serde_json::json!({"type": "placed", "origin": ["1", "2", "3"], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let cases = [
        serde_json::json!({"type": "draft", "body": "B", "faces": [[1, 2, 3]], "angle": "5 deg", "pull": [0, 0, 1], "neutral": plane}),
        serde_json::json!({"type": "split", "body": "B", "plane": plane, "tool": {"body": "T", "point": [1, 2, 3]},
            "tool_faces": [[4, 5, 6]], "plane_trim": {"planes": [trim]}}),
    ];
    let body_delta = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
    let other_delta = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
    let doc = crate::Document::default();
    let vals = doc.evaluation_values();
    for value in cases {
        for feature_moves in [false, true] {
            for body_moves in [false, true] {
                for tool_moves in [false, true] {
                    let mut kind: FeatureKind = serde_json::from_value(value.clone()).unwrap();
                    let moved = |body: &str| match body {
                        "B" if body_moves => Some(body_delta),
                        "T" if tool_moves => Some(other_delta),
                        _ => None,
                    };
                    kind.transform_geometry_with_bodies(if feature_moves { &other_delta } else { &crate::IDENTITY }, &moved);
                    let source = match &kind {
                        FeatureKind::Draft { neutral, .. } => neutral,
                        FeatureKind::Split { plane, .. } => plane,
                        _ => panic!("not a body plane"),
                    };
                    let resolved = doc.resolve_plane_in(&vals, source, 0, 0, None).unwrap();
                    let (origin, normal) = if body_moves { ([5.0, 1.0, 7.0], [0.0, -1.0, 0.0]) } else { ([0.0, 0.0, 5.0], [0.0, 0.0, 1.0]) };
                    assert!(resolved.origin.dist(cad_values::Vec3::from(origin)) < 1e-12, "{kind:?}");
                    assert!(resolved.normal().dist(cad_values::Vec3::from(normal)) < 1e-12, "{kind:?}");
                    if let FeatureKind::Split { tool, tool_faces, plane_trim, .. } = &kind {
                        let want = if tool_moves { [3.0, 7.0, 10.0] } else { [1.0, 2.0, 3.0] };
                        assert_eq!(tool.as_ref().unwrap().point.0, cad_values::Vec3::from(want));
                        let want = if tool_moves { [0.0, 10.0, 13.0] } else { [4.0, 5.0, 6.0] };
                        assert_eq!(tool_faces[0].0, cad_values::Vec3::from(want));
                        let trim = doc.resolve_plane_in(&vals, &plane_trim.as_ref().unwrap().planes[0], 0, 0, None).unwrap();
                        let want = if feature_moves { [3.0, 7.0, 10.0] } else { [1.0, 2.0, 3.0] };
                        assert!(trim.origin.dist(cad_values::Vec3::from(want)) < 1e-12);
                        assert!(trim.normal().dist(cad_values::Vec3::Z) < 1e-12);
                    }
                }
            }
        }
    }
}

/// A joint-origin seat carries its sketch dependency, including deletion with that sketch.
#[test]
fn a_tag_origin_seat_reports_and_follows_its_input_sketch() {
    use crate::joints::{JointOrigin, Snap};
    let mut doc = crate::Document::default();
    let sketch = doc
        .add_feature(
            FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() },
            Some("Seat sketch"),
        )
        .unwrap();
    let kind = FeatureKind::AmalgamTag {
        remove: vec![crate::BodyName("Cutter".into())],
        add: Vec::new(),
        new: Vec::new(),
        seat: Some(crate::AlignFrame::Origin { origin: Box::new(JointOrigin::new(0, Snap::SketchPoint { sketch, point: "p1".into(), x: None })) }),
    };
    assert_eq!(kind.input_sketches(), vec![sketch]);
    assert_eq!(kind.referenced_features(), vec![sketch]);
    let mut copied = kind.clone();
    copied.remap_refs(&BTreeMap::from([(sketch, 41), (41, 42)]), &BTreeMap::new());
    assert_eq!(copied.input_sketches(), vec![41], "the sketch identity is remapped once");
    let tag = doc.add_feature(kind, Some("Tool tag")).unwrap();
    assert_eq!(doc.delete_feature(sketch).unwrap(), vec![sketch, tag]);
}

#[test]
fn an_amalgam_tag_supplies_no_bodies() {
    // A tag only labels bodies that are there already.
    let (_, value) = fixtures().into_iter().find(|(name, _)| *name == "amalgam_tag").unwrap();
    let kind: FeatureKind = serde_json::from_value(value).unwrap();
    assert!(!kind.can_supply_bodies());
}

/// A saved origin's sketch remains a dependency when only the origin's stable id is stored.
#[test]
fn amalgamate_saved_and_inline_origins_report_their_sketch_dependencies() {
    use crate::joints::{JointOrigin, NamedOrigin, Snap};
    let mut doc = crate::Document::default();
    let sketch = doc
        .add_feature(
            FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() },
            Some("Seed sketch"),
        )
        .unwrap();
    doc.assembly.origins.push(NamedOrigin {
        id: 73,
        name: "Seat".into(),
        export_frame: false,
        origin: JointOrigin::new(0, Snap::SketchPoint { sketch, point: "p1".into(), x: None }),
    });
    let tool = serde_json::json!({"source": {"path": "tool.sc", "revision": "content-v1:0"}, "tag": "Tool", "records": {"bodies": []}, "roles": []});
    let saved: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "amalgamate", "tool": tool, "seeds": [{"type": "saved_origin", "origin": 73}]
    }))
    .unwrap();
    assert_eq!(doc.feature_input_sketches(&saved), vec![sketch]);
    assert_eq!(doc.feature_references(&saved), vec![sketch]);
    let inline: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "amalgamate", "tool": tool, "seeds": [{"type": "frame", "frame": {
            "type": "origin", "origin": {"occurrence": 0, "snap": {"type": "sketch_point", "sketch": sketch, "point": "p1"}}
        }}]
    }))
    .unwrap();
    assert_eq!(inline.input_sketches(), vec![sketch]);
    assert_eq!(inline.referenced_features(), vec![sketch]);
    let first = doc.add_feature(saved, Some("Saved origin tool")).unwrap();
    let second = doc.add_feature(inline, Some("Inline origin tool")).unwrap();
    assert_eq!(doc.delete_feature(sketch).unwrap(), vec![sketch, first, second]);
}

/// A copied Amalgamate finds its seed by the copied sketch, and its copy's faces keep the names
/// the features after it know them by.
#[test]
fn an_amalgamates_faces_keep_their_names_when_its_sketch_takes_another_id() {
    let tool = serde_json::json!({"source": {"path": "tool.sc", "revision": "content-v1:0"}, "tag": "Tool", "records": {"bodies": []}, "roles": []});
    let mut kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "amalgamate", "tool": tool, "seeds": [{"type": "frame", "frame": {"type": "sketch_point", "sketch": 4, "point": "b"}}]
    }))
    .unwrap();
    for (from, to) in [(4, 11), (11, 20)] {
        kind.remap_refs(&BTreeMap::from([(from, to)]), &BTreeMap::new());
        let FeatureKind::Amalgamate { seeds, .. } = &kind else { panic!("still an Amalgamate") };
        assert_eq!(seeds[0].key().unwrap(), format!("S{to}.point:b"));
        assert_eq!(seeds[0].copy_name().unwrap(), "S4.point:b");
    }
}
