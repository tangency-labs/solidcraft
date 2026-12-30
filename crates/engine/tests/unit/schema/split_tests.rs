use std::collections::BTreeSet;

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use super::{SplitBodyParams, SplitFaceParams};
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<SplitBodyParams>(),
        &[
            "body",
            "body_name",
            "body_names",
            "curves",
            "extend",
            "keep_name_at",
            "line",
            "name",
            "participants",
            "plane",
            "sketch",
            "tool",
            "tool_bodies",
            "tool_body_features",
            "tool_faces",
            "tool_plane",
            "tool_sheet",
            "trim_piece",
            "trim_planes",
            "whole_curves",
        ],
    );
    assert_keys(
        input_schema_for::<SplitFaceParams>(),
        &[
            "body",
            "body_name",
            "body_names",
            "direction",
            "face_bodies",
            "faces",
            "loops",
            "name",
            "participants",
            "plane",
            "sketch",
            "tool",
            "wires",
        ],
    );
}

/// The design the split calls work on, at `level`, and the sketch ids `Cuts` and `Ring`:
/// - `B`, a 40 x 30 x 20 mm box from the origin (its top at z = 20);
/// - `Tool`, a box whose face at y = 10, extended, crosses `B`'s top (the point [20, 10, 27] is
///   on it);
/// - the sketch `Cuts` on XY, two lines across `B` at x = 10 (id `cut`) and x = 30;
/// - the sketch `Ring` on XY, a circle `c` beside `B`, so no straight line;
/// - the construction plane `Mid`, 20 mm along X from YZ, through the middle of `B`.
fn design(level: ParamCheck) -> (Session, Value, Value, Value) {
    let mut s = crate::schema::tests::session_at(level);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run("solid.box", json!({"corner": [-5, 10, 25], "length": 50, "width": 5, "height": 5, "body_name": "Tool"}));
    let cuts = run("sketch.create", json!({"plane": "XY", "name": "Cuts"}))["sketch"].clone();
    run("sketch.line", json!({"points": [[10, -5], [10, 35]], "ids": ["cut"]}));
    run("sketch.line", json!({"points": [[30, -5], [30, 35]]}));
    run("sketch.finish", json!({}));
    let ring = run("sketch.create", json!({"plane": "XY", "name": "Ring"}))["sketch"].clone();
    run("sketch.circle.center", json!({"center": [60, 60], "radius": 2, "id": "c"}));
    run("sketch.finish", json!({}));
    let mid = run("construct.plane.offset", json!({"base": "YZ", "offset": 20, "name": "Mid"}))["feature"].clone();
    assert!(cuts.is_u64() && ring.is_u64() && mid.is_u64(), "{cuts} {ring} {mid}");
    (s, cuts, ring, mid)
}

/// Calls that fail today give the same message in strict, each on a fresh [`design`]: what the
/// contracts check (the body, the faces, each tool's form) and what they leave to the handler (a
/// body, sketch, line, plane or face the design lacks, a sketch curve that misses the body, a tool
/// point off the tool, and no tool at all). Split Face without `faces` is left out: today it says
/// "`faces` must be a list of points or face names", and strict "`faces` is required", as for
/// every missing key.
#[test]
fn strict_keeps_todays_errors() {
    let (_, cuts, ring, _) = design(ParamCheck::Off);
    let cases = [
        ("solid.split_body", json!({})),
        ("solid.split_body", json!({"plane": "XY"})),
        ("solid.split_body", json!({"body": 5, "plane": "XY"})),
        ("solid.split_body", json!({"body": null, "plane": "XY"})),
        ("solid.split_body", json!({"body": "Nope", "plane": "XY"})),
        ("solid.split_body", json!({"body": "B"})),
        ("solid.split_body", json!({"body": "B", "plane": null, "tool": null, "sketch": null, "line": null})),
        ("solid.split_body", json!({"body": "B", "plane": true})),
        ("solid.split_body", json!({"body": "B", "plane": 7.5})),
        ("solid.split_body", json!({"body": "B", "plane": -1})),
        ("solid.split_body", json!({"body": "B", "plane": "Nowhere"})),
        ("solid.split_body", json!({"body": "B", "plane": "Cuts"})),
        ("solid.split_body", json!({"body": "B", "plane": {"origin": [0, 0, 0]}})),
        ("solid.split_body", json!({"body": "B", "plane": {"origin": "here", "normal": [1, 0, 0]}})),
        ("solid.split_body", json!({"body": "B", "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.split_body", json!({"body": "B", "tool": "Tool"})),
        ("solid.split_body", json!({"body": "B", "tool": {"point": [20, 10, 27]}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": 5, "point": [20, 10, 27]}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Tool"}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Tool", "point": [20, 10]}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Nope", "point": [20, 10, 27]}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Tool", "point": [500, 500, 500]}})),
        ("solid.split_body", json!({"body": "B", "sketch": "Cuts", "line": "cut"})),
        ("solid.split_body", json!({"body": "B", "sketch": -1, "line": "cut"})),
        ("solid.split_body", json!({"body": "B", "sketch": 999, "line": "cut"})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "line": null})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "line": 5})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "line": "nope"})),
        ("solid.split_body", json!({"body": "B", "sketch": ring, "line": "c"})),
        ("solid.split_body", json!({"body": "B", "line": "cut"})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "extend": "x"})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "line": "cut", "extend": 1})),
        ("solid.split_body", json!({"body": "B", "curves": 5})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "curves": [1]})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "curves": ["cut", "cut"]})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "curves": []})),
        ("solid.split_face", json!({"faces": 5, "plane": "XY"})),
        ("solid.split_face", json!({"faces": [], "plane": "XY"})),
        ("solid.split_face", json!({"faces": [[10, 15]], "plane": "XY"})),
        ("solid.split_face", json!({"faces": [[500, 500, 500]], "plane": "Mid"})),
        ("solid.split_face", json!({"faces": ["NoSuchFace"], "plane": "Mid"})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "body": "Nope", "plane": "Mid"})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]]})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "plane": null, "tool": null, "sketch": null})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "plane": true})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "plane": "Nowhere"})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"normal": [0, 0, 0]}})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "tool": "Tool"})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "tool": {"body": "Tool", "point": "here"}})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "tool": {"body": "Nope", "point": [20, 10, 27]}})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "sketch": true})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "sketch": "Nope"})),
    ];
    for (id, p) in cases {
        let error = |level: ParamCheck| design(level).0.execute(id, &p).err().map(|e| e.to_string());
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    }
}

/// #28993: a sketch tool with neither `line` nor `curves` names both ways of giving one. The
/// engine takes a whole chain in `curves`, so a refusal that names `line` alone hides it, and the
/// dialog that reads this contract offers one curve because of it.
#[test]
fn a_sketch_tool_with_no_curve_names_both_line_and_curves() {
    let (_, cuts, _, _) = design(ParamCheck::Off);
    for p in [json!({"body": "B", "sketch": cuts}), json!({"body": "B", "sketch": cuts, "curves": []})] {
        let e = design(ParamCheck::Off).0.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} should fail"));
        assert!(e.contains("`line`"), "{p}: {e}");
        assert!(e.contains("`curves`"), "{p}: {e}");
    }
}

/// #13127: each contract takes what its input schema allows: each call's check finds no issue
/// exactly when the call matches the schema. A call that gives no tool matches it; the handler
/// refuses it.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let body = input_schema_for::<SplitBodyParams>();
    let face = input_schema_for::<SplitFaceParams>();
    for (id, schema, p, takes) in [
        ("solid.split_body", &body, json!({"body": "B", "plane": "XY"}), true),
        ("solid.split_body", &body, json!({"body": "B", "plane": 3}), true),
        ("solid.split_body", &body, json!({"body": "B", "trim_planes": ["Mid", {"saved_plane": 0}]}), true),
        ("solid.split_body", &body, json!({"body": "B", "trim_planes": [{"saved_plane": -1}]}), false),
        ("solid.split_body", &body, json!({"body": "B", "trim_planes": [{"saved_plane": "0"}]}), false),
        (
            "solid.split_body",
            &body,
            json!({"body": "B", "plane": {"origin": [0, "w", 0], "normal": [1, 0, 0]}, "name": "S", "body_names": ["L", "R"]}),
            true,
        ),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T", "point": [0, 0, 0]}}), true),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T", "point": [0, 0, 0]}, "tool_plane": true}), true),
        (
            "solid.split_body",
            &body,
            json!({"body": "B", "tool": {"body": "T", "point": [0, 0, 0]}, "tool_sheet": "body", "tool_bodies": ["U", "V"]}),
            true,
        ),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T", "point": [0, 0, 0]}, "tool_sheet": "body", "tool_bodies": "U"}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T", "point": [0, 0, 0]}, "tool_sheet": "body", "tool_bodies": [1]}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool_plane": "yes"}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T", "point": {"x": 0, "y": 0, "z": 0}, "side": 1}}), true),
        ("solid.split_body", &body, json!({"body": "B", "sketch": 4, "line": "cut", "participants": ["*"]}), true),
        ("solid.split_body", &body, json!({"body": "B", "sketch": null, "line": null, "tool": null, "plane": null}), true),
        ("solid.split_body", &body, json!({"body": "B", "line": "cut"}), true),
        ("solid.split_body", &body, json!({"body": ""}), true),
        ("solid.split_body", &body, json!({}), false),
        ("solid.split_body", &body, json!({"body": 5, "plane": "XY"}), false),
        ("solid.split_body", &body, json!({"body": "B", "plane": true}), false),
        ("solid.split_body", &body, json!({"body": "B", "plane": -1}), false),
        ("solid.split_body", &body, json!({"body": "B", "plane": {"origin": [0, 0, 0]}}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool": "T"}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": "T"}}), false),
        ("solid.split_body", &body, json!({"body": "B", "tool": {"body": 1, "point": [0, 0, 0]}}), false),
        ("solid.split_body", &body, json!({"body": "B", "sketch": "Cuts", "line": "cut"}), false),
        ("solid.split_body", &body, json!({"body": "B", "sketch": -2, "line": "cut"}), false),
        ("solid.split_body", &body, json!({"body": "B", "sketch": 4, "line": 7}), false),
        ("solid.split_body", &body, json!({"body": "B", "plane": "XY", "faces": [[0, 0, 0]]}), false),
        ("solid.split_body", &body, json!({"body": "B", "plane": "XY", "body_name": 3}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "plane": "XY"}), true),
        (
            "solid.split_face",
            &face,
            json!({"faces": ["F1", {"point": [1, 2, 3]}], "body": "B", "plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}),
            true,
        ),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "tool": {"body": "T", "point": [1, 2, 3]}}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": "Cuts"}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": 7, "name": "Split", "participants": ["*"]}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": "Cuts", "loops": true}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": "Cuts", "loops": null}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "tool": null, "sketch": null, "plane": null, "body": null}), true),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]]}), true),
        ("solid.split_face", &face, json!({"plane": "XY"}), false),
        ("solid.split_face", &face, json!({"faces": [], "plane": "XY"}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2]], "plane": "XY"}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "body": 5, "plane": "XY"}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": true}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "sketch": "Cuts", "loops": "yes"}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "tool": {"point": [1, 2, 3]}}), false),
        ("solid.split_face", &face, json!({"faces": [[1, 2, 3]], "plane": "XY", "line": "cut"}), false),
    ] {
        let schema = schema.as_value();
        let issues = crate::schema::issues(id, &p);
        assert_eq!(issues.is_empty(), takes, "{id} {p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{id} {p}");
    }
}

/// #13127: both commands reply with `FeatureResult`, with the keys they gave before, for each
/// tool: in Warn, without warnings, so their contracts take each call. Split Face changes `B` and
/// makes nothing; Split Body cuts `B` in two, so two bodies are made or changed between them.
#[test]
fn split_body_and_split_face_reply_with_feature_result() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let before = BTreeSet::from(["feature", "name", "bodies", "created_bodies", "changed_bodies", "removed_bodies", "warning", "ms"]);
    let (_, cuts, _, mid) = design(ParamCheck::Warn);
    let calls = [
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.split_face", json!({"faces": [[10, 15, 20]], "body": "B", "plane": "Mid", "name": "Halves"})),
        ("solid.split_face", json!({"faces": [[20, 5, 20]], "body": "B", "tool": {"body": "Tool", "point": [20, 10, 27]}})),
        ("solid.split_face", json!({"faces": [[20, 15, 20]], "sketch": "Cuts", "tool": null, "plane": null})),
        ("solid.split_face", json!({"faces": [[20, 15, 20]], "sketch": cuts.clone(), "participants": ["B"]})),
        ("solid.split_body", json!({"body": "B", "plane": {"origin": [20, 0, "0 mm"], "normal": [1, 0, 0]}})),
        ("solid.split_body", json!({"body": "B", "plane": mid, "name": "Halves"})),
        ("solid.split_body", json!({"body": "B", "plane": "Mid", "tool": null, "sketch": null, "line": null})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Tool", "point": [20, 10, 27]}})),
        ("solid.split_body", json!({"body": "B", "tool": {"body": "Tool", "point": [20, 10, 27]}, "tool_plane": true})),
        ("solid.split_body", json!({"body": "B", "sketch": cuts, "line": "cut"})),
    ];
    for (id, p) in calls {
        let (mut s, ..) = design(ParamCheck::Warn);
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{id} {p}: {r}");
        let keys: BTreeSet<&str> = r.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, before, "{id} {p}: {r}");
        let count = |key: &str| r[key].as_array().map_or(0, Vec::len);
        if id == "solid.split_face" {
            assert_eq!((count("created_bodies"), r["changed_bodies"].clone()), (0, json!(["B"])), "{id} {p}: {r}");
        } else {
            assert!(count("created_bodies") >= 1 && count("created_bodies") + count("changed_bodies") == 2, "{id} {p}: {r}");
        }
    }
}

#[test]
fn a_planar_split_tool_refuses_a_curved_face_without_changing_the_design() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    s.execute("solid.box", &json!({"length":40,"width":30,"height":20,"body_name":"Target"})).unwrap();
    s.execute("solid.cylinder", &json!({"diameter":20,"height":40,"base":[20,15,-10],"operation":"new","body_name":"Tool"})).unwrap();
    let before = s.doc.to_json();
    let error = s.execute("solid.split_body", &json!({"body":"Target","tool":{"body":"Tool","point":[30,15,5]},"tool_plane":true})).unwrap_err();
    assert!(error.to_string().contains("no longer planar"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A 10 mm cube from (0, 0, 5), and `Sheet`, a surface of two faces across it: a line at y = 5
/// from x = -3 to 5, then a line rising 1 in 2 to (13, 9), extruded 20 mm up from XY. The
/// first face is the plane y = 5 (the point [1, 5, 10] is on it), the second rises from x = 5
/// (the point [9, 7, 10] is on it), so they meet at a crease inside the cube.
fn bent_sheet() -> Session {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run("sketch.create", json!({"plane": "XY", "name": "Bend"}));
    let curves = run("sketch.line", json!({"points": [[-3, 5], [5, 5], [13, 9]]}))["created"]["curves"].clone();
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "Bend", "curves": curves, "distance": 20, "body_name": "Sheet"}));
    s
}

/// The volumes of the bodies made from `Cube`, smallest first.
fn cube_parts(s: &Session) -> Vec<f64> {
    let st = s.model.state();
    let mut v: Vec<f64> =
        st.bodies.iter().filter(|b| b.name.starts_with("Cube")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// #9305: Split Body cuts with the picked faces of a surface body as they are, or with the whole
/// surface body, not only with one face extended. The first face extended is the plane y = 5,
/// which halves the cube (500 mm³ each). Both faces as they are leave under them
/// 10 · (5 · 5 + ∫ (5 + (x - 5) / 2) dx over x 5…10) = 562.5 mm³, and 437.5 mm³ above. The
/// choice is saved, and a reopened design builds the same parts.
#[test]
fn split_body_cuts_with_picked_faces_or_the_whole_surface_body() {
    let near = |v: &[f64], want: [f64; 2]| v.len() == 2 && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let tool = json!({"body": "Sheet", "point": [1, 5, 10]});
    let mut s = bent_sheet();
    s.execute("solid.split_body", &json!({"body": "Cube", "tool": tool})).unwrap();
    assert!(near(&cube_parts(&s), [500.0, 500.0]), "{:?}", cube_parts(&s));
    for (sheet, extra) in [("faces", json!({"tool_faces": [[9, 7, 10]]})), ("body", json!({}))] {
        let mut s = bent_sheet();
        let mut p = json!({"body": "Cube", "tool": tool, "tool_sheet": sheet});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        let id = s.execute("solid.split_body", &p).unwrap_or_else(|e| panic!("{p}: {e}"))["feature"].as_u64().unwrap();
        assert!(near(&cube_parts(&s), [437.5, 562.5]), "{p}: {:?}", cube_parts(&s));
        let saved = s.doc.to_json();
        assert!(saved.contains(&format!("\"tool_sheet\": \"{sheet}\"")), "{saved}");
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none(), "{p}");
        assert!(near(&cube_parts(&reopened), [437.5, 562.5]), "{p}: {:?}", cube_parts(&reopened));
    }
}

/// #9305 review: tool faces used as they are cut where the tool is shown. The sheet is built in a
/// component moved 2 mm along y, so it runs along y = 7 and its crease is at x = 5; the root
/// cube under it keeps 10 · (5 · 7 + ∫ (7 + (x - 5) / 2) dx over x 5…10) = 762.5 mm³ and
/// 237.5 mm³ above, not the 562.5 and 437.5 of the sheet's own frame. The tool points are where
/// the faces are shown.
#[test]
fn split_body_by_faces_meets_a_moved_tool_where_it_is_shown() {
    let near = |v: &[f64], want: [f64; 2]| v.len() == 2 && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    for (sheet, extra) in [("faces", json!({"tool_faces": [[9, 9, 10]]})), ("body", json!({}))] {
        let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("solid.box", json!({"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        run("component.create", json!({"name": "Part", "grounded": false}));
        run("sketch.create", json!({"plane": "XY", "name": "Bend"}));
        let curves = run("sketch.line", json!({"points": [[-3, 5], [5, 5], [13, 9]]}))["created"]["curves"].clone();
        run("sketch.finish", json!({}));
        run("surface.extrude", json!({"sketch": "Bend", "curves": curves, "distance": 20, "body_name": "Sheet"}));
        run("component.activate", json!({"component": "root"}));
        run("occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 2, 0]}));
        run("component.capture_position", json!({}));
        let mut p = json!({"body": "Cube", "tool": {"body": "Sheet", "point": [1, 7, 10]}, "tool_sheet": sheet});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        run("solid.split_body", p.clone());
        assert!(near(&cube_parts(&s), [237.5, 762.5]), "{p}: {:?}", cube_parts(&s));
    }
}

/// The volumes of the bodies named `Block…`, smallest first.
fn block_parts(s: &Session) -> Vec<f64> {
    let st = s.model.state();
    let mut v: Vec<f64> =
        st.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// #33019: a tool face extended cuts where the tool is shown too. A 10 mm block at the origin,
/// and in a component a flat sheet drawn on the plane x = `drawn`, the component then moved along
/// x so the sheet is shown at x = `shown`. Split Body by the sheet's face, picked where it is
/// shown, with `tool_sheet` (none: left at its default, `extended`).
fn block_split_by_a_moved_sheet(drawn: f64, shown: f64, tool_sheet: Option<&str>) -> (Session, Result<Value, String>) {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run("component.create", json!({"name": "ToolPart", "grounded": false}));
    run("construct.plane.offset", json!({"base": "YZ", "offset": drawn, "name": "Tool plane"}));
    run("sketch.create", json!({"plane": "Tool plane", "name": "TS"}));
    run("sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [15, 15]}));
    run("sketch.finish", json!({}));
    run("surface.patch", json!({"sketch": "TS", "body_name": "Tool"}));
    run("component.activate", json!({"component": "root"}));
    run("occurrence.move", json!({"occurrence": "ToolPart:1", "space": "world", "translate": [shown - drawn, 0, 0]}));
    let mut p = json!({"body": "Block", "tool": {"body": "Tool", "point": [shown, 5, 5]}});
    if let Some(sheet) = tool_sheet {
        p["tool_sheet"] = json!(sheet);
    }
    let split = s.execute("solid.split_body", &p).map_err(|e| e.to_string());
    (s, split)
}

/// #33019: the sheet drawn at x = −7, clear of the block, and shown at x = 5 was used where it is
/// drawn, and the split refused ("the tool does not split the body"). Drawn at x = 3 and shown at
/// x = 8, it cut at x = 3 (300 and 700 mm³), not where it is shown (800 and 200). Extended or as
/// it is, the face cuts where it is shown; moving the component after moves the cut with it.
#[test]
fn split_body_by_an_extended_face_meets_a_moved_tool_where_it_is_shown() {
    let near = |v: &[f64], want: [f64; 2]| v.len() == 2 && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    for sheet in [None, Some("extended"), Some("faces")] {
        let (s, split) = block_split_by_a_moved_sheet(-7.0, 5.0, sheet);
        assert!(split.is_ok(), "{sheet:?}: {split:?}");
        assert!(near(&block_parts(&s), [500.0, 500.0]), "{sheet:?}: {:?}", block_parts(&s));
        let (mut s, split) = block_split_by_a_moved_sheet(3.0, 8.0, sheet);
        assert!(split.is_ok(), "{sheet:?}: {split:?}");
        assert!(near(&block_parts(&s), [200.0, 800.0]), "{sheet:?}: {:?}", block_parts(&s));
        s.execute("occurrence.move", &json!({"occurrence": "ToolPart:1", "space": "world", "translate": [-4, 0, 0]})).unwrap();
        assert!(near(&block_parts(&s), [400.0, 600.0]), "{sheet:?}, moved to x = 4: {:?}", block_parts(&s));
    }
}

/// `split-moved-tool-face-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI from the
/// sheet drawn at x = 3 and shown at x = 8 above (#33019), the block cut at x = 3: 300 and
/// 700 mm³. Opened now, the rebuild says the block came out differently and keeps it as saved;
/// Undo shows it rebuilt, cut where the sheet is shown: 200 and 800 mm³.
#[test]
fn a_block_split_by_a_moved_face_in_0_64_0_says_it_came_out_differently() {
    let near = |v: &[f64], want: [f64; 2]| v.len() == 2 && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-moved-tool-face-0.64.0.sc");
    let mut opened = crate::schema::tests::session_at(ParamCheck::Strict);
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(near(&block_parts(&opened), [300.0, 700.0]), "shown as 0.64.0 saved it at first: {:?}", block_parts(&opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(near(&block_parts(&opened), [300.0, 700.0]), "kept as saved: {:?}", block_parts(&opened));
    opened.execute("edit.undo", &json!({})).unwrap();
    assert!(near(&block_parts(&opened), [200.0, 800.0]), "{:?}", block_parts(&opened));
}

/// #16078: a block 60 high on XY whose outline is the 125 wide back edge at y = 100, two sides
/// drawn 15° in from its ends, and an arc of radius 75 about (0, 75) through the origin between
/// them; and a surface swept across it: an arc of radius 160 on the back face (its top at z = 40,
/// its ends at x = ±62.5, the block's back corners) swept down an arc of radius 170 in YZ to
/// (y 0, z 7.48). The sheet's side edges only touch the block, at its back corners. Split Body
/// refused it ("the tool does not split the body"); the sheet extended now splits it into two
/// valid bodies that make up the block: the outline's area (the trapezoid and the circular
/// segment under it, cut off by the chord between the arc's ends) × 60.
#[test]
fn a_swept_surface_whose_edges_only_touch_the_body_splits_it() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    // Where the sides meet the arc: from (±62.5, 100) at 15° off −y, on the circle about (0, 75).
    let (x, y): (f64, f64) = (38.565435068231494, 10.674987617583618);
    run("sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run("sketch.line", json!({"points": [[-x, y], [-62.5, 100], [62.5, 100], [x, y]]}));
    run("sketch.arc.three_point", json!({"start": [x, y], "through": [0, 0], "end": [-x, y]}));
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"sketch": "Outline", "distance": 60, "body_name": "Block"}));
    run("sketch.create", json!({"plane": {"origin": [0, 100, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run("sketch.arc.center_point", json!({"center": [0, -120], "start": [62.5, 27.288], "end": [-62.5, 27.288], "id": "across"}));
    run("sketch.finish", json!({}));
    run("sketch.create", json!({"plane": "YZ", "name": "Path"}));
    run("sketch.arc.center_point", json!({"center": [100, -130], "start": [100, 40], "end": [0, 18900f64.sqrt() - 130.0], "id": "down"}));
    run("sketch.finish", json!({}));
    run("surface.sweep", json!({"sketch": "Profile", "curves": ["across"], "path_sketch": "Path", "path": ["down"], "body_name": "Sheet"}));
    run("solid.split_body", json!({"body": "Block", "tool": {"body": "Sheet", "point": [0, 50, 32.4808]}, "tool_sheet": "extended"}));
    let st = s.model.state();
    let parts: Vec<_> = st.bodies.iter().filter(|b| b.name.starts_with("Block")).collect();
    assert_eq!(parts.len(), 2, "{:?}", parts.iter().map(|b| &b.name).collect::<Vec<_>>());
    for b in &parts {
        assert!(b.body.validity().is_empty(), "{}: {:?}", b.name, b.body.validity());
    }
    let half = (x / 75.0).det_asin();
    let segment = 75.0 * 75.0 * (2.0 * half - (2.0 * half).det_sin()) / 2.0;
    let area = (125.0 + 2.0 * x) / 2.0 * (100.0 - y) + segment;
    let total: f64 = parts.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!((total - area * 60.0).abs() < 1e-6 * total, "{total} vs {}", area * 60.0);
}

/// #9305: what Split Body by faces refuses, each leaving the design as it was: the first face
/// alone (it ends inside the cube), `tool_faces` without `tool_sheet` "faces", a point off the
/// tool, the whole of a solid that misses the body, an infinite plane with a sheet, and a mode it does not know.
#[test]
fn split_body_by_faces_refuses_what_does_not_cut_through() {
    let mut s = bent_sheet();
    s.execute("solid.box", &json!({"corner": [30, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    let tool = json!({"body": "Sheet", "point": [1, 5, 10]});
    for (p, says) in [
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "faces"}), "do not cut the body through: the tool ends inside the body"),
        (json!({"body": "Cube", "tool": tool, "tool_faces": [[9, 7, 10]]}), "needs `tool_sheet`"),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "faces", "tool_faces": [[500, 500, 500]]}), "not on a face"),
        (
            json!({"body": "Cube", "tool": {"body": "Block", "point": [30, 2, 2]}, "tool_sheet": "body"}),
            "`Block` does not cut `Cube` through: the tool misses the body by 20.000 mm",
        ),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_plane": true}), "takes no `tool_sheet`"),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "nope"}), "tool_sheet"),
    ] {
        let before = s.doc.to_json();
        let e = s.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// A 10 mm cube from (0, 0, 5), and three flat surface bodies, each a sketch line on XY extruded
/// 20 mm up, so each crosses the whole cube: `AtX3` the plane x = 3 (the point [3, 2, 10] is on
/// it), `AtX8` the plane x = 8, and `AtY6` the plane y = 6. `Away`, the plane x = 50, misses the
/// cube.
fn flat_sheets() -> Session {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    for (name, a, b) in [("AtX3", [3, -5], [3, 15]), ("AtX8", [8, -5], [8, 15]), ("AtY6", [-5, 6], [15, 6]), ("Away", [50, -5], [50, 15])] {
        run("sketch.create", json!({"plane": "XY", "name": name}));
        let curves = run("sketch.line", json!({"points": [a, b]}))["created"]["curves"].clone();
        run("sketch.finish", json!({}));
        run("surface.extrude", json!({"sketch": name, "curves": curves, "distance": 20, "body_name": name}));
    }
    s
}

/// #13303: Split Body with the whole surface body cuts with several surface bodies at once, each
/// as it is. `AtX3` and `AtX8` cut the cube into slabs 3, 5 and 2 mm thick: 300, 500 and
/// 200 mm³. `AtX8` crosses only the piece past x = 3 and leaves the other. `AtX3` and `AtY6`
/// cross: `AtY6` cuts both pieces `AtX3` leaves, into 3 · 6 · 10 = 180, 7 · 6 · 10 = 420,
/// 3 · 4 · 10 = 120 and 7 · 4 · 10 = 280 mm³. The other bodies are saved, and a reopened design
/// builds the same parts.
#[test]
fn split_body_cuts_with_several_whole_surface_bodies() {
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    for (others, want) in [(json!(["AtX8"]), vec![200.0, 300.0, 500.0]), (json!(["AtY6"]), vec![120.0, 180.0, 280.0, 420.0])] {
        let mut s = flat_sheets();
        let p = json!({"body": "Cube", "tool": {"body": "AtX3", "point": [3, 2, 10]}, "tool_sheet": "body", "tool_bodies": others});
        let id = s.execute("solid.split_body", &p).unwrap_or_else(|e| panic!("{p}: {e}"))["feature"].as_u64().unwrap();
        assert!(near(&cube_parts(&s), &want), "{p}: {:?}", cube_parts(&s));
        let saved = s.doc.to_json();
        assert!(saved.contains("\"tool_bodies\""), "{saved}");
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none(), "{p}");
        assert!(near(&cube_parts(&reopened), &want), "{p}: {:?}", cube_parts(&reopened));
    }
}

/// #36522: a surface that leaves the body whole is refused with the reason: how far it misses the
/// body, or that it reaches it without going through, or that it lies inside it. A 10 mm cube
/// with x and y from 0 to 10 and z from 5 to 15, and planes at right angles to x, 20 mm high from z = 0:
/// at x = 50 (40 mm clear), at x = 5 over y from -5 to 5 (half way), and at x = 5 over y from 4
/// to 6 and z from 9 to 11 (inside).
#[test]
fn split_body_says_how_a_tool_that_does_not_cut_lies() {
    let mut s = flat_sheets();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "Half"}));
    let curves = run("sketch.line", json!({"points": [[5, -5], [5, 5]]}))["created"]["curves"].clone();
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "Half", "curves": curves, "distance": 20, "body_name": "Half"}));
    run("sketch.create", json!({"plane": {"origin": [0, 0, 9], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Within"}));
    let curves = run("sketch.line", json!({"points": [[5, 4], [5, 6]]}))["created"]["curves"].clone();
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "Within", "curves": curves, "distance": 2, "body_name": "Within"}));
    run("sketch.create", json!({"plane": "XY", "name": "Bent"}));
    let curves = run("sketch.line", json!({"points": [[40, -5], [40, 5], [5, 5]]}))["created"]["curves"].clone();
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "Bent", "curves": curves, "distance": 20, "body_name": "Bent"}));
    run("solid.box", json!({"corner": [-5, 5, -5], "length": 10, "width": 25, "height": 30, "body_name": "Block"}));
    for (tool, point, sheet, says) in [
        // its other face is tried too, and reaches the cube
        (
            "Bent",
            [40, 0, 10],
            "extended",
            "the tool face does not cut `Cube` through, even extended: the tool reaches the body, but does not go all the way through",
        ),
        // a face of a solid is a sheet as well
        ("Block", [0, 5, 22], "faces", "the tool faces do not cut the body through: the tool ends inside the body"),
        ("Away", [50, 2, 10], "extended", "the tool face does not cut `Cube` through, even extended: the tool misses the body by 40.000 mm"),
        ("Away", [50, 2, 10], "body", "the tool faces do not cut the body through: the tool misses the body by 40.000 mm"),
        ("Away", [50, 2, 10], "faces", "the tool faces do not cut the body through: the tool misses the body by 40.000 mm"),
        ("Half", [5, -2, 10], "body", "the tool faces do not cut the body through: the tool ends inside the body"),
        ("Within", [5, 5, 10], "body", "the tool faces do not cut the body through: the tool lies inside the body and reaches none of its faces"),
    ] {
        let before = s.doc.to_json();
        let p = json!({"body": "Cube", "tool": {"body": tool, "point": point}, "tool_sheet": sheet});
        let e = s.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// #36522: a surface body wholly inside a solid tool isn't said to be missed by it. The 10 mm plane
/// from (5, 5) lies 5 mm inside a 20 mm cube.
#[test]
fn split_body_says_a_surface_body_lies_inside_a_solid_tool() {
    let mut s = cube_and(&[]);
    s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Flat"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [5, 5], "p1": [15, 15]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("surface.patch", &json!({"sketch": "Flat", "body_name": "Sheet"})).unwrap();
    let p = json!({"body": "Sheet", "tool": {"body": "Cube", "point": [0, 5, 5]}, "tool_sheet": "body"});
    let e = s.execute("solid.split_body", &p).unwrap_err().to_string();
    assert!(e.contains("`Cube` does not cut `Sheet` through: the whole body lies inside the tool"), "{e}");
}

/// #40668: a part of the body that a whole surface body passes by comes out once. A split saved
/// without `passed_by_once` keeps both copies, for what is built on them.
#[test]
fn split_body_by_several_surface_bodies_gives_a_part_passed_by_once() {
    let mut s = flat_sheets();
    s.execute("solid.box", &json!({"corner": [0, 30, 5], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["Cube"]}))
        .unwrap();
    let p = json!({"body": "Cube", "tool": {"body": "AtX3", "point": [3, 2, 10]}, "tool_sheet": "body", "tool_bodies": ["AtX8"]});
    s.execute("solid.split_body", &p).unwrap();
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(near(&cube_parts(&s), &[200.0, 300.0, 500.0, 1000.0]), "{:?}", cube_parts(&s));
    let mut older: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = older["features"].as_array_mut().unwrap().last_mut().unwrap();
    assert_eq!(split.as_object_mut().unwrap().remove("passed_by_once"), Some(json!(true)));
    let older = crate::session_new(solidcraft_doc::Document::from_json(&older.to_string()).unwrap());
    assert!(near(&cube_parts(&older), &[200.0, 300.0, 500.0, 1000.0, 1000.0]), "{:?}", cube_parts(&older));
}

/// #13303: what Split Body with several surface bodies refuses, each leaving the design as it
/// was: other bodies without `tool_sheet` "body" or with a plane, a body the design lacks, a solid that misses the body, the tool's
/// body again, one body twice, and a body that cuts no piece.
#[test]
fn split_body_by_several_surface_bodies_refuses_what_cannot_cut() {
    let mut s = flat_sheets();
    s.execute("solid.box", &json!({"corner": [30, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    let tool = json!({"body": "AtX3", "point": [3, 2, 10]});
    for (p, says) in [
        (json!({"body": "Cube", "tool": tool, "tool_bodies": ["AtX8"]}), "`tool_bodies` and `tool_body_features` need `tool_sheet` \"body\""),
        (json!({"body": "Cube", "plane": "XY", "tool_bodies": ["AtX8"]}), "needs a face `tool`"),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Nope"]}), "no body `Nope`"),
        (
            json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Block"]}),
            "`Block` does not cut `Cube` through: the tool misses the body by 20.000 mm",
        ),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": ["AtX3"]}), "a splitting tool twice"),
        (json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": ["AtX8", "AtX8"]}), "a splitting tool twice"),
        (
            json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Away"]}),
            "`Away` does not cut `Cube` through: the tool misses the body by 40.000 mm",
        ),
    ] {
        let before = s.doc.to_json();
        let e = s.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// A 20 mm cube `Cube` at the origin, and the solids `make` adds.
fn cube_and(make: &[(&str, Value)]) -> Session {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Cube"})).unwrap();
    for (id, p) in make {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    s
}

fn block(name: &str, corner: [f64; 3], size: [f64; 3]) -> (&'static str, Value) {
    let [length, width, height] = size;
    ("solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "new", "body_name": name}))
}

/// #2588: a solid picked whole splits a body along the solid's own faces: the part inside it,
/// and the rest. A face of the solid extended does not: a rounded edge runs on as a full
/// cylinder. Each part inside, by hand (the cube is 8000 mm³, and the parts add up to it):
/// - the reported block, with an edge rounded by 2 mm, reaches 17 along x, 10 along y and 4 up,
///   less the corner the round takes off: 17 · (10 · 4 - (4 - π)) mm³;
/// - a 6 mm square bar through the cube, 6 · 6 · 20 = 720; the same bar ending inside it at
///   z = 12, 6 · 6 · 12 = 432; and a 6 mm cube wholly inside, 216;
/// - a bar across a corner edge, flush with two sides: 6 · 6 · 20 = 720;
/// - a ball of radius 8 about the corner (20, 20, 20), an eighth of it: 4/3 · π · 512 / 8.
///
/// The solid stays as it was, and a reopened design builds the same parts.
#[test]
fn split_body_cuts_with_a_whole_solid() {
    let pi = std::f64::consts::PI;
    let round = ("solid.fillet", json!({"edges": [[7, 10, 4]], "radius": 2}));
    for (make, point, inside) in [
        (vec![block("Tool", [-3.0, -10.0, -3.0], [20.0, 20.0, 7.0]), round], [7, -10, 0], 17.0 * (40.0 - (4.0 - pi))),
        (vec![block("Tool", [5.0, 5.0, -5.0], [6.0, 6.0, 30.0])], [5, 8, 10], 720.0),
        (vec![block("Tool", [5.0, 5.0, -5.0], [6.0, 6.0, 17.0])], [5, 8, 10], 432.0),
        (vec![block("Tool", [5.0, 5.0, 5.0], [6.0, 6.0, 6.0])], [5, 8, 8], 216.0),
        (vec![block("Tool", [0.0, 0.0, 0.0], [6.0, 6.0, 20.0])], [6, 3, 10], 720.0),
        (
            vec![("solid.sphere", json!({"radius": 8, "center": [20, 20, 20], "operation": "new", "body_name": "Tool"}))],
            [28, 20, 20],
            4.0 / 3.0 * pi * 512.0 / 8.0,
        ),
    ] {
        let mut want = [inside, 8000.0 - inside];
        want.sort_by(f64::total_cmp);
        let near = |v: &[f64]| v.len() == 2 && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3);
        let mut s = cube_and(&make);
        let whole = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Tool").unwrap().body).unwrap().volume;
        let tool = whole(&s);
        let p = json!({"body": "Cube", "tool": {"body": "Tool", "point": point}, "tool_sheet": "body"});
        let id = s.execute("solid.split_body", &p).unwrap_or_else(|e| panic!("{make:?}: {e}"))["feature"].as_u64().unwrap();
        assert!(near(&cube_parts(&s)), "{make:?}: {:?}, not {want:?}", cube_parts(&s));
        // The part inside keeps the body's name, though the rest is larger (#39553).
        let kept = solidcraft_kernel::measure(&s.model.state().body("Cube").unwrap().body).unwrap().volume;
        assert!((kept - inside).abs() < 1e-3, "{make:?}: {kept}");
        assert_eq!(whole(&s), tool, "{make:?}");
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none(), "{make:?}");
        assert!(near(&cube_parts(&reopened)), "{make:?}: {:?}", cube_parts(&reopened));
    }
}

/// #2588: a solid that leaves nothing to split off is refused, and the design stays as it was:
/// it misses the body, only touches it, or holds all of it.
#[test]
fn split_body_refuses_a_whole_solid_that_does_not_cut() {
    for (tool, point, why) in [
        (block("Tool", [50.0, 0.0, 0.0], [6.0, 6.0, 6.0]), [50, 3, 3], "the tool misses the body by 30.000 mm"),
        (block("Tool", [20.0, 0.0, 0.0], [6.0, 20.0, 20.0]), [26, 3, 3], "the tool touches the body, but the whole body is on one side of its faces"),
        (block("Tool", [-5.0, -5.0, -5.0], [40.0, 40.0, 40.0]), [-5, 3, 3], "the whole body lies inside the tool"),
    ] {
        let mut s = cube_and(std::slice::from_ref(&tool));
        let before = s.doc.to_json();
        let p = json!({"body": "Cube", "tool": {"body": "Tool", "point": point}, "tool_sheet": "body"});
        let e = s.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(&format!("`Tool` does not cut `Cube` through: {why}")), "{tool:?}: {e}");
        assert_eq!(s.doc.to_json(), before, "{tool:?}");
    }
}

/// #2588: solids cut together, and with a surface body, each the pieces it crosses. Two bars
/// through the cube, 4 · 4 and 6 · 6 mm, leave 320, 720 and 6960 mm³. The plane x = 10 with the
/// 6 mm bar over x 7…13 cuts the bar and the rest in two: 3 · 6 · 20 = 360 twice, and
/// 4000 - 360 = 3640 twice.
#[test]
fn split_body_cuts_with_several_solids_and_a_surface_body() {
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let mut s = cube_and(&[block("A", [2.0, 2.0, -5.0], [4.0, 4.0, 30.0]), block("B", [7.0, 7.0, -5.0], [6.0, 6.0, 30.0])]);
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Half"})).unwrap();
    let curves = s.execute("sketch.line", &json!({"points": [[10, -5], [10, 25]]})).unwrap()["created"]["curves"].clone();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("surface.extrude", &json!({"sketch": "Half", "curves": curves, "distance": 30, "body_name": "Sheet"})).unwrap();
    for (tool, point, others, want) in [
        ("A", [2, 4, 10], json!(["B"]), vec![320.0, 720.0, 6960.0]),
        ("Sheet", [10, 1, 10], json!(["B"]), vec![360.0, 360.0, 3640.0, 3640.0]),
        ("B", [7, 8, 10], json!(["Sheet"]), vec![360.0, 360.0, 3640.0, 3640.0]),
    ] {
        let p = json!({"body": "Cube", "tool": {"body": tool, "point": point}, "tool_sheet": "body", "tool_bodies": others});
        s.execute("solid.split_body", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(near(&cube_parts(&s), &want), "{p}: {:?}", cube_parts(&s));
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

/// #2588: a solid cuts where it is shown, at its component's placement and at a further one, and
/// the split follows its size. The 6 mm bar of `Part` stands at x 1…7, moved by 2 to 3…9; its
/// second placement, 11 further along x, is at 14…20, flush with the cube's side.
#[test]
fn split_body_cuts_with_a_solid_where_it_is_shown() {
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let mut s = cube_and(&[]);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("parameters.add", json!({"name": "wide", "expression": "6 mm"}));
    run("component.create", json!({"name": "Part", "grounded": false}));
    run("solid.box", json!({"corner": [1, 5, -5], "length": "wide", "width": 6, "height": 30, "body_name": "Bar"}));
    run("component.activate", json!({"component": "root"}));
    run("occurrence.move", json!({"occurrence": "Part:1", "translate": [2, 0, 0]}));
    run("component.capture_position", json!({}));
    run("occurrence.copy", json!({"component": "Part", "translate": [11, 0, 0]}));
    let p = json!({"body": "Cube", "tool": {"body": "Bar", "point": [3, 8, 10]}, "tool_sheet": "body", "tool_bodies": ["Bar (Part:2)"]});
    run("solid.split_body", p);
    let bounds = |s: &Session| -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> = s
            .model
            .state()
            .bodies
            .iter()
            .filter(|b| b.name.starts_with("Cube"))
            .map(|b| b.body.exact_bounds().unwrap())
            .map(|b| (b.min.x, b.max.x))
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    };
    assert!(near(&cube_parts(&s), &[720.0, 720.0, 6560.0]), "{:?} {:?}", cube_parts(&s), bounds(&s));
    let b = bounds(&s);
    assert!((b[1].0 - 3.0).abs() < 1e-6 && (b[2].1 - 20.0).abs() < 1e-6, "{b:?}");
    s.execute("parameters.change", &json!({"name": "wide", "expression": "4 mm"})).unwrap();
    assert!(near(&cube_parts(&s), &[480.0, 480.0, 7040.0]), "{:?} {:?}", cube_parts(&s), bounds(&s));
}

/// #2588: a surface body is split by a solid too, along the solid's faces: the 20 · 20 mm face
/// z = 10 by a 6 mm square bar through it leaves 36 and 364 mm².
#[test]
fn split_body_splits_a_surface_body_with_a_whole_solid() {
    let mut s = cube_and(&[block("Bar", [5.0, 5.0, -5.0], [6.0, 6.0, 30.0])]);
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Flat"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 20]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("surface.patch", &json!({"sketch": "Flat", "body_name": "Sheet"})).unwrap();
    let p = json!({"body": "Sheet", "tool": {"body": "Bar", "point": [5, 8, 10]}, "tool_sheet": "body"});
    s.execute("solid.split_body", &p).unwrap();
    let mut areas: Vec<f64> =
        s.model.state().bodies.iter().filter(|b| b.name.starts_with("Sheet")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).collect();
    areas.sort_by(f64::total_cmp);
    assert!(areas.len() == 2 && (areas[0] - 36.0).abs() < 1e-6 && (areas[1] - 364.0).abs() < 1e-6, "{areas:?}");
}

/// #13303 review: another surface body from a further placement of a component cuts where that
/// placement puts it, not at the component's first. `Slice`, the plane x = 1, is in `Part`, and a
/// copy of `Part` 6 mm along x puts `Slice (Part:2)` at x = 7. With `AtX3` it cuts the cube into
/// slabs 3, 4 and 3 mm thick: 300, 400 and 300 mm³. The first placement would leave 100, 200
/// and 700.
#[test]
fn split_body_cuts_with_a_surface_body_where_its_placement_puts_it() {
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let mut s = flat_sheets();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("component.create", json!({"name": "Part", "grounded": false}));
    run("sketch.create", json!({"plane": "XY", "name": "SliceSketch"}));
    let curves = run("sketch.line", json!({"points": [[1, -5], [1, 15]]}))["created"]["curves"].clone();
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "SliceSketch", "curves": curves, "distance": 20, "body_name": "Slice"}));
    run("component.activate", json!({"component": "root"}));
    run("occurrence.copy", json!({"component": "Part", "translate": [6, 0, 0]}));
    let p = json!({"body": "Cube", "tool": {"body": "AtX3", "point": [3, 2, 10]}, "tool_sheet": "body", "tool_bodies": ["Slice (Part:2)"]});
    let id = run("solid.split_body", p.clone())["feature"].as_u64().unwrap();
    assert!(near(&cube_parts(&s), &[300.0, 300.0, 400.0]), "{p}: {:?}", cube_parts(&s));
    // The tool keeps the placement's name, which a rename of the component or of the body
    // changes (`Slice (Panel:2)`, then `Blade (Panel:2)`): the split follows it, and a reopened
    // design cuts the same slabs, as a combine's tool and a sketch's projection do.
    for (cmd, p) in [("component.rename", json!({"component": "Part", "name": "Panel"})), ("body.rename", json!({"body": "Slice", "name": "Blade"}))]
    {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let error = reopened.model.result(id).and_then(|r| r.error.clone());
        assert!(error.is_none(), "{cmd} {p}: {error:?}");
        assert!(near(&cube_parts(&reopened), &[300.0, 300.0, 400.0]), "{cmd} {p}: {:?}", cube_parts(&reopened));
    }
}

/// #22525: Split Body splits a surface body along whole surface bodies into its regions, each a
/// surface body of its own. `Shell` is a cylinder r = 50 surface extruded 100 up. `Pad` and
/// `Pad2` are rectangular tubes on YZ extruded 80 along +x, so each crosses the shell's wall
/// once near x = 50: `Pad` over |y| ≤ 10, z 40…60, `Pad2` over |y| ≤ 10, z 10…25. On the wall
/// each cuts out a patch of height h and angle 2·asin(10/50): area h · 50 · 2·asin(0.2), so
/// 2000·asin(0.2) = 402.716 and 1500·asin(0.2) = 302.037 mm². The rest is the shell's
/// 2π · 50 · 100 = 31415.927 mm² less both. A tube that misses the shell
/// is refused, and a reopened design builds the same parts.
#[test]
fn split_body_splits_a_surface_body_into_its_regions() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "ShellSketch"}));
    run("sketch.circle.center", json!({"center": [0, 0], "radius": 50, "id": "rim"}));
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "ShellSketch", "curves": ["rim"], "distance": 100, "body_name": "Shell"}));
    for (name, z0, z1) in [("Pad", 40, 60), ("Pad2", 10, 25), ("Miss", 200, 220)] {
        run("sketch.create", json!({"plane": "YZ", "name": name}));
        let curves = run("sketch.rectangle.two_point", json!({"p0": [-10, z0], "p1": [10, z1]}))["created"]["curves"].clone();
        run("sketch.finish", json!({}));
        run("surface.extrude", json!({"sketch": name, "curves": curves, "distance": 80, "body_name": name}));
    }
    let areas = |s: &Session| {
        let st = s.model.state();
        let shells: Vec<_> = st.bodies.iter().filter(|b| b.name.starts_with("Shell")).collect();
        assert!(shells.iter().all(|b| b.body.is_surface()), "every piece is a surface body");
        let mut v: Vec<f64> = shells.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let whole = 2.0 * std::f64::consts::PI * 50.0 * 100.0;
    let (pad, pad2) = (2000.0 * 0.2f64.det_asin(), 1500.0 * 0.2f64.det_asin());
    let near = |v: &[f64], want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3 * b);
    assert!(near(&areas(&s), &[whole]));

    let before = s.doc.to_json();
    let tool = json!({"body": "Pad", "point": [40, 10, 50]});
    for (p, says) in [
        (
            json!({"body": "Shell", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Miss"]}),
            "`Miss` does not cut `Shell` through: the tool misses the body by 100.000 mm",
        ),
        (
            json!({"body": "Shell", "tool": {"body": "Miss", "point": [40, 10, 210]}, "tool_sheet": "body"}),
            "`Miss` does not cut `Shell` through: the tool misses the body by 100.000 mm",
        ),
    ] {
        let e = s.execute("solid.split_body", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }

    let one = json!({"body": "Shell", "tool": tool, "tool_sheet": "body"});
    s.execute("solid.split_body", &one).unwrap_or_else(|e| panic!("{one}: {e}"));
    assert!(near(&areas(&s), &[pad, whole - pad]), "{:?}", areas(&s));
    s.execute("edit.undo", &json!({})).unwrap();

    let both = json!({"body": "Shell", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Pad2"]});
    let id = s.execute("solid.split_body", &both).unwrap_or_else(|e| panic!("{both}: {e}"))["feature"].as_u64().unwrap();
    let want = [pad2, pad, whole - pad - pad2];
    assert!(near(&areas(&s), &want), "{:?}", areas(&s));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.result(id).unwrap().error.is_none());
    assert!(near(&areas(&reopened), &want), "{:?}", areas(&reopened));
}

/// #22525: a closed surface body (a full turn of a closed profile, whose shells close) splits
/// into surface regions too, not as a solid. `Ring` turns the rectangle r 5…10 by 10 high
/// about Z: walls 2π·10·10 and 2π·5·10, ends 2·π(10² − 5²), 450π mm² in all. The plane y = 2
/// (`Cut`, a line on XY extruded both ways) cuts it into two arches. Past y = 2 lie the walls'
/// 10·10·(π − 2·asin 0.2) and 5·10·(π − 2·asin 0.4) and twice the end's part, a segment
/// r²·acos(2/r) − 2·√(r² − 4) of r = 10 less one of r = 5; the other arch is the rest.
#[test]
fn split_body_splits_a_closed_surface_body_into_its_regions() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("sketch.create", json!({"plane": "XZ", "name": "R"}));
    run("sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, -10]}));
    run("sketch.finish", json!({}));
    run("surface.revolve", json!({"sketch": "R", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "body_name": "Ring"}));
    run("sketch.create", json!({"plane": "XY", "name": "Line"}));
    run("sketch.line", json!({"points": [[-20, 2], [20, 2]], "ids": ["l1"]}));
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "Line", "curves": ["l1"], "distance": 40, "direction": "symmetric", "body_name": "Cut"}));
    assert!(s.model.state().body("Ring").is_some_and(|b| b.is_closed_sheet()), "the ring is a closed surface body");

    let p = json!({"body": "Ring", "tool": {"body": "Cut", "point": [15, 2, 0]}, "tool_sheet": "body"});
    s.execute("solid.split_body", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    let st = s.model.state();
    let rings: Vec<_> = st.bodies.iter().filter(|b| b.name.starts_with("Ring")).collect();
    assert!(rings.iter().all(|b| b.is_surface() && b.body.is_surface()), "every piece is an open surface body");
    let mut areas: Vec<f64> = rings.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).collect();
    areas.sort_by(f64::total_cmp);
    let pi = std::f64::consts::PI;
    let segment = |r: f64| r * r * (2.0 / r).det_acos() - 2.0 * (r * r - 4.0).sqrt();
    let far = 100.0 * (pi - 2.0 * 0.2f64.det_asin()) + 50.0 * (pi - 2.0 * 0.4f64.det_asin()) + 2.0 * (segment(10.0) - segment(5.0));
    let mut want = [far, 450.0 * pi - far];
    want.sort_by(f64::total_cmp);
    assert!(areas.len() == 2 && areas.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3 * b), "{areas:?} want {want:?}");
}

/// #1552 with #22525: sketch curves split a surface body into its regions too, each a surface
/// body. `Shell` is a cylinder r = 50 surface extruded 100 up; the curves lie on XY, so their
/// sheet runs along Z through the whole wall. The line x = 30 (as `curves` with `extend: false`,
/// and as `line` with `extend` on, which cuts a surface body by its sheet, not as a solid) meets
/// the wall at angle ±acos 0.6, so the region past it is 2·acos 0.6 · 50 · 100 = 10000·acos 0.6
/// mm². The arc about (50, 0), r 30, through (20, 0) meets it where
/// x² + y² = 50² and (x − 50)² + y² = 30², at x = 41: 10000·acos 0.82 mm² past it. The rest
/// is the shell's 2π · 50 · 100 less that.
#[test]
fn split_body_splits_a_surface_body_along_sketch_curves() {
    let pi = std::f64::consts::PI;
    let whole = 2.0 * pi * 50.0 * 100.0;
    for (cut, past) in [("line", 10000.0 * 0.6f64.det_acos()), ("line extended", 10000.0 * 0.6f64.det_acos()), ("arc", 10000.0 * 0.82f64.det_acos())]
    {
        let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("sketch.create", json!({"plane": "XY", "name": "ShellSketch"}));
        run("sketch.circle.center", json!({"center": [0, 0], "radius": 50, "id": "rim"}));
        run("sketch.finish", json!({}));
        run("surface.extrude", json!({"sketch": "ShellSketch", "curves": ["rim"], "distance": 100, "body_name": "Shell"}));
        let sk = run("sketch.create", json!({"plane": "XY", "name": "Cut"}))["sketch"].as_u64().unwrap();
        let p = if cut.starts_with("line") {
            run("sketch.line", json!({"points": [[30, -60], [30, 60]], "ids": ["c"]}));
            if cut == "line" {
                json!({"body": "Shell", "sketch": sk, "curves": ["c"], "extend": false})
            } else {
                json!({"body": "Shell", "sketch": sk, "line": "c"})
            }
        } else {
            let made = run("sketch.arc.center_point", json!({"center": [50, 0], "start": [50, 30], "end": [50, -30]}));
            let id = made["created"]["curves"][0].clone();
            json!({"body": "Shell", "sketch": sk, "line": id})
        };
        run("sketch.finish", json!({}));
        run("solid.split_body", p.clone());
        let st = s.model.state();
        let shells: Vec<_> = st.bodies.iter().filter(|b| b.name.starts_with("Shell")).collect();
        assert!(shells.iter().all(|b| b.body.is_surface()), "{cut}: every piece is a surface body");
        let mut areas: Vec<f64> = shells.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).collect();
        areas.sort_by(f64::total_cmp);
        let want = [past, whole - past];
        assert!(areas.len() == 2 && areas.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3 * b), "{cut} {p}: {areas:?} want {want:?}");
    }
}

/// #35235: Split Body by a sketch circle exactly tangent to the body's top face splits the box
/// into three closed solids (the main body below the cylinder and two slivers above it that
/// touched along the tangent line), while a circle tangent from outside still refuses cleanly.
/// Box [0, 700] x [-30, 30] x [0, 7] (294 000 mm³), circle on YZ at (0, -243) radius 250:
/// each sliver has cross-section ∫₀³⁰ (250 − √(250² − y²)) dy, volume 12 627.356956 mm³, and
/// the lower piece is 294 000 − 2 · sliver = 268 745.286088 mm³.
#[test]
fn split_body_by_tangent_sketch_circle_splits_into_three_closed_solids() {
    let r = 250.0f64;
    let w = 30.0f64;
    let sliver = 700.0 * (r * w - 0.5 * (w * (r * r - w * w).sqrt() + r * r * (w / r).det_asin()));
    let lower = 700.0 * 60.0 * 7.0 - 2.0 * sliver;
    let want = [sliver, sliver, lower];

    for (label, use_curves) in [("curves", true), ("line", false)] {
        let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{label} {id} {p}: {e}"));
        run("solid.box", json!({"corner": [0, -30, 0], "length": 700, "width": 60, "height": 7, "body_name": "Board"}));
        let sk = run("sketch.create", json!({"plane": "YZ", "name": "Cut"}))["sketch"].as_u64().unwrap();
        run("sketch.circle.center", json!({"center": [0, -243], "radius": 250, "id": "cut"}));
        run("sketch.finish", json!({}));
        let p = if use_curves {
            json!({"body": "Board", "sketch": sk, "curves": ["cut"], "extend": false})
        } else {
            json!({"body": "Board", "sketch": sk, "line": "cut"})
        };
        let id = run("solid.split_body", p.clone())["feature"].as_u64().unwrap();
        let volumes = |s: &Session| {
            let st = s.model.state();
            let pieces: Vec<_> = st.bodies.iter().filter(|b| b.name.starts_with("Board")).collect();
            assert!(pieces.iter().all(|b| !b.body.is_surface()), "{label}: every piece is a closed solid");
            let mut v: Vec<f64> = pieces.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
            v.sort_by(f64::total_cmp);
            v
        };
        let got = volumes(&s);
        assert!(got.len() == 3 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4 * b), "{label}: got {got:?} want {want:?}");
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none(), "{label}: reopen failed");
        let got_reopened = volumes(&reopened);
        assert!(
            got_reopened.len() == 3 && got_reopened.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4 * b),
            "{label} reopen: got {got_reopened:?} want {want:?}"
        );
    }

    // A circle tangent to the top face from outside (z = 257, r = 250) does not cut through.
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    s.execute("solid.box", &json!({"corner": [0, -30, 0], "length": 700, "width": 60, "height": 7, "body_name": "Board"})).unwrap();
    let sk = s.execute("sketch.create", &json!({"plane": "YZ", "name": "Kiss"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.circle.center", &json!({"center": [0, 257], "radius": 250, "id": "kiss"})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let err = s
        .execute("solid.split_body", &json!({"body": "Board", "sketch": sk, "curves": ["kiss"], "extend": false}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(err.contains("do not cut"), "exterior tangent circle should be refused: {err}");
}

/// #41061: a circle and a line that both touch one hole part the wedge between the three from the
/// rest, whichever cuts first. The wedge meets the rest along the two touching lines only, so it
/// is a body of its own; with the circle first it stayed in one body with the rest, and nothing
/// said so. Block 40 x 30 x 20 with a hole of radius 2.5 at (12, 15); the circle of radius 3 at
/// (6.5, 15), or mirrored at (17.5, 15), where the line of contact is the seam of the hole's wall;
/// the line y = 12.5. In section the wedge is the trapezoid of the hole's centre, its foot on the
/// line, the circle's crossing of the line and its centre, less a quarter of the hole and the
/// circle's sector: 46.707449 mm³.
#[test]
fn a_circle_and_a_line_that_touch_one_hole_split_a_block_alike_in_either_order() {
    let (a, b, h) = (2.5f64, 3.0f64, 20.0f64);
    let pi = std::f64::consts::PI;
    let half = (b * b - a * a).sqrt();
    let wedge = h * (a * (2.0 * (a + b) - half) / 2.0 - pi * a * a / 4.0 - b * b * (a / b).det_asin() / 2.0);
    // the circle's part below the line, and what is left of the block above and below
    let below = b * b * (a / b).det_acos() - a * half;
    let (above_circle, under) = (h * (pi * b * b - below), h * (40.0 * 12.5 - below));
    let above = h * (40.0 * 17.5 - pi * a * a) - above_circle - wedge;
    for x in [6.5, 17.5] {
        for circle_first in [true, false] {
            let label = format!("circle at {x}, circle first {circle_first}");
            let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
            let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{label} {id} {p}: {e}"));
            run("solid.box", json!({"length": 40, "width": 30, "height": h, "body_name": "Block"}));
            run("solid.cylinder", json!({"base": [12, 15, -5], "radius": a, "height": 30, "operation": "cut"}));
            let sk = run("sketch.create", json!({"plane": "XY", "name": "Cuts"}))["sketch"].as_u64().unwrap();
            run("sketch.circle.center", json!({"center": [x, 15], "radius": b, "id": "ring"}));
            run("sketch.line", json!({"points": [[-5, 12.5], [45, 12.5]], "ids": ["cut"]}));
            run("sketch.finish", json!({}));
            let order = if circle_first { ["ring", "cut"] } else { ["cut", "ring"] };
            for curve in order {
                // every body the curve crosses, as the pieces of the first split are cut again
                let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
                let mut split = 0;
                for body in bodies {
                    split += usize::from(s.execute("solid.split_body", &json!({"body": body, "sketch": sk, "line": curve})).is_ok());
                }
                assert!(split > 0, "{label}: {curve} splits nothing");
            }
            let mut got: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
            got.sort_by(f64::total_cmp);
            let want = [wedge, h * below, above_circle, under, above];
            let mut want = want.to_vec();
            want.sort_by(f64::total_cmp);
            assert!(got.len() == 5 && got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6 * b), "{label}: got {got:?} want {want:?}");
        }
    }
}
