use serde_json::Value;
use solidcraft_derive::json;

use super::{
    ArcSlotCenterParams, ArcSlotResult, ArcSlotThreePointParams, ArcTangentParams, BiarcSplineEditParams, BiarcSplineParams, BiarcSplineResult,
    BlendCurveParams, CenterlineParams, ConicParams, ControlPointDegreeSplineParams, ControlPointSplineParams, DrawResult, EditTextParams,
    EditTextResult, EllipseParams, FitPointSplineParams, InfiniteLineParams, LineTypeResult, MidpointLineParams, SegmentKindParams,
    SegmentKindResult, SketchTextParams, SlotCenterPointParams, SplineInsertPointParams, SplineInsertPointResult, SplineRemovePointParams,
    SplineRemovePointResult, SplineReverseParams, SplineReverseResult, TextResult, ThreeTangentCircleParams, TwoTangentCircleParams,
};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn biarc_schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<BiarcSplineParams>(), &["construction", "nodes", "ratios", "sketch"]);
    assert_keys(input_schema_for::<BiarcSplineEditParams>(), &["curve", "mode", "ratio", "ratios", "sketch", "span"]);
}

#[test]
fn biarc_fit_point_snap_references_add_the_ordinary_sketch_constraints() {
    use cad_values::Vec2;
    use solidcraft_geom::prelude::*;
    use solidcraft_sketch::ConstraintKind;

    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.point", &json!({"id": "anchor", "point": [-30, -8], "connect": false})).unwrap();
    for (id, points) in [("guide", [[-22, 2], [-10, 2]]), ("cross1", [[21, 6], [32, 6]]), ("cross2", [[26, 1], [26, 10]])] {
        s.execute("sketch.line", &json!({"ids": [id], "points": points, "construction": true, "connect": false, "infer": false})).unwrap();
    }
    s.execute("sketch.circle.center", &json!({"center": [12, -5], "radius": 5, "id": "refcircle", "construction": true})).unwrap();
    let created = s
        .execute(
            "sketch.spline.biarc",
            &json!({"nodes": [
                {"point": [-29, -7], "tangent": [4, 0], "reference": "anchor"},
                {"point": [-15, 3], "tangent": [4, 0], "reference": "mid:guide"},
                {"point": [13, 2], "tangent": [4, 0], "reference": "on:refcircle:12,1"},
                {"point": [27, 7], "tangent": [4, 0], "reference": "x:cross1+cross2:27,6"}
            ]}),
        )
        .unwrap();
    let sk = s.doc.sketch(sketch).unwrap();
    let spline = sk.biarc_spline(created["curve"].as_str().unwrap()).unwrap();
    let fit: Vec<_> = spline.nodes.iter().map(|node| sk.point_index(&node.point).unwrap()).collect();
    let anchor = sk.point_index("anchor").unwrap();
    assert_ne!(fit[0], anchor);
    for (&point, [x, y]) in fit.iter().zip([[-30.0, -8.0], [-16.0, 2.0], [12.0, 0.0], [26.0, 6.0]]) {
        assert!(sk.point(point).unwrap().dist(Vec2::new(x, y)) < 1e-8);
    }
    let guide = sk.curve_index("guide").unwrap();
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if p == fit[0] && q == anchor)));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { p, l } if p == fit[1] && l == guide)));
    for (fit_point, curve) in [(fit[2], "refcircle"), (fit[3], "cross1"), (fit[3], "cross2")] {
        let curve = sk.curve_index(curve).unwrap();
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == fit_point && c == curve)));
    }
    sk.validate_biarc_splines().unwrap();
}

#[test]
fn biarc_vertex_snap_projects_and_constrains_in_one_undo_step() {
    use cad_values::Vec2;
    use solidcraft_geom::prelude::*;
    use solidcraft_sketch::ConstraintKind;

    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    s.execute("solid.box", &json!({"corner": [20, 10, 15], "length": 10, "width": 12, "height": 8})).unwrap();
    let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let command = "sketch.spline.biarc";
    let first = json!({"point": [21, 11], "tangent": [4, 0], "reference": "vertex:20,10,15"});
    for second in [json!({"point": [40, 22], "tangent": [4, 0], "reference": "missing_point"}), json!({"point": [20, 10], "tangent": [4, 0]})] {
        assert!(s.execute(command, &json!({"nodes": [first, second]})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }

    let created = s.execute(command, &json!({"nodes": [first, {"point": [40, 22], "tangent": [4, 0]}]})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    let sk = s.doc.sketch(sketch).unwrap();
    let spline = sk.biarc_spline(created["curve"].as_str().unwrap()).unwrap();
    let fit = sk.point_index(&spline.nodes[0].point).unwrap();
    let anchor = sk.points.iter().position(|p| p.link.is_some() && p.pos.dist(Vec2::new(20.0, 10.0)) < 1e-8).unwrap();
    assert_ne!(fit, anchor);
    assert!(sk.point(fit).unwrap().dist(sk.point(anchor).unwrap()) < 1e-8);
    assert!(sk.points[fit].link.is_none() && !sk.points[fit].fixed);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if p == fit && q == anchor)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn biarc_vertex_snaps_refuse_later_geometry_without_substituting_an_earlier_corner() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})).unwrap();
    let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.box", &json!({"corner": [10, 0, 9], "length": 1, "width": 1, "height": 1, "operation": "new"})).unwrap();
    s.execute("sketch.edit", &json!({"sketch": sketch, "restore_marker": false})).unwrap();
    let before = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    let first = json!({"point": [0, 10], "tangent": [4, 0], "reference": "vertex:0,10,10"});
    let error = s
        .execute("sketch.spline.biarc", &json!({"nodes": [first, {"point": [11, 0], "tangent": [4, 0], "reference": "vertex:11,0,10"}]}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("comes after the sketch in the timeline"), "{error}");
    assert_eq!(s.doc.to_json(), before, "the first node's projection is rolled back too");
    assert_eq!((s.undo.len(), s.redo.len()), history);
    assert_eq!(s.active_sketch, Some(sketch));
    let created =
        s.execute("sketch.spline.biarc", &json!({"nodes": [first, {"point": [10, 0], "tangent": [4, 0], "reference": "vertex:10,0,10"}]})).unwrap();
    assert_eq!(created["sketch"]["solved"], true, "{created}");
    assert_eq!(s.undo.len(), history.0 + 1);
    s.doc.sketch(sketch).unwrap().validate_biarc_splines().unwrap();
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<SplineReverseParams>(), &["curve", "sketch"]);
    assert_keys(input_schema_for::<SplineRemovePointParams>(), &["curve", "point", "sketch"]);
    let insert = input_schema_for::<SplineInsertPointParams>();
    assert_keys(insert.clone(), &["at", "curve", "end", "sketch"]);
    // `curve` is required by the type, `at` by the transform: the handler's own message is what a
    // caller hears for a missing `at`, which is the message it gives for a point it cannot read.
    let mut required: Vec<&str> = insert.as_value()["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    required.sort_unstable();
    assert_eq!(required, ["at", "curve"]);
    assert_eq!(insert.as_value()["properties"]["end"]["enum"], json!(["start", "end"]));
    let reply = output_schema_for::<SplineInsertPointResult>();
    let reply = reply.as_value();
    let required: Vec<&str> = reply.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(!required.contains(&"param_warnings"), "{reply}");
}

#[test]
fn biarc_spline_edit_keeps_nodes_tangents_and_member_ids_through_reopen() {
    use cad_values::{Seg2, Vec2};
    use solidcraft_geom::prelude::*;

    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let sketch = s.execute("sketch.create", &json!({"plane": "XY", "name": "Biarc"})).unwrap()["sketch"].as_u64().unwrap();
    let nodes = json!([
        {"point": [0, 0], "tangent": [1, 0]},
        {"point": [24, 12], "tangent": [2, 0]},
        {"point": [48, 12], "tangent": [1, 0]}
    ]);
    let run_schema = |s: &mut Session, command, params| {
        let result = s.execute(command, &params).unwrap();
        let schema = output_schema_for::<BiarcSplineResult>();
        assert!(conforms(schema.as_value(), schema.as_value(), &result), "{result}");
        result
    };
    let created = run_schema(&mut s, "sketch.spline.biarc", json!({"nodes": nodes}));
    let id = created["curve"].as_str().unwrap();
    let member = &created["curves"][1];
    let created_ids = created["created"]["curves"].as_array().unwrap();
    assert_eq!(created_ids.len(), 7);
    assert!(created["curves"].as_array().unwrap().iter().all(|id| created_ids.contains(id)));
    assert_eq!(created["ratios"], json!([0.5, 0.5]));
    let pieces = |s: &Session| -> Vec<Seg2> {
        let sk = s.doc.sketch(sketch).unwrap();
        let spline = sk.biarc_spline(id).unwrap();
        spline
            .curves()
            .map(|id| {
                let i = sk.curve_index(id).unwrap();
                let piece = sk.segs(i)[0];
                if sk.curves[i].reversed { piece.reversed() } else { piece }
            })
            .collect()
    };
    let before = pieces(&s);
    let edited = run_schema(&mut s, "sketch.spline.biarc.edit", json!({"curve": member, "ratios": [0.3, 0.5]}));
    assert_eq!(edited["curve"], created["curve"]);
    assert_eq!(edited["curves"], created["curves"]);
    assert_eq!(edited["ratios"], json!([0.3, 0.5]));
    let after = pieces(&s);
    assert!(after[0].end().dist(before[0].end()) > 2.0);
    assert_eq!(after[2..], before[2..]);
    assert!(matches!(after.as_slice(), [Seg2::Arc { .. }, Seg2::Arc { .. }, Seg2::Line { .. }, Seg2::Line { .. }]));
    for (piece, t, point) in [(0, 0.0, Vec2::ZERO), (1, 1.0, Vec2::new(24.0, 12.0)), (3, 1.0, Vec2::new(48.0, 12.0))] {
        assert!(after[piece].point_at(t).dist(point) < 1e-9);
        assert!(after[piece].derivative(t).normalized().unwrap().dist(Vec2::X) < 1e-9);
    }
    for pair in after.windows(2) {
        assert!(pair[0].end().dist(pair[1].start()) < 1e-9);
        assert!(pair[0].derivative(1.0).normalized().unwrap().dist(pair[1].derivative(0.0).normalized().unwrap()) < 1e-9);
    }
    let saved = s.doc.to_json();
    for invalid in [json!([0.2]), json!([0.2, 1.0])] {
        assert!(s.execute("sketch.spline.biarc.edit", &json!({"curve": id, "ratios": invalid})).is_err());
        assert_eq!(s.doc.to_json(), saved);
    }
    assert!(s.execute("sketch.trim", &json!({"curve": member, "at": [10, 3]})).is_err());
    assert_eq!(s.doc.to_json(), saved);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pieces(&s), before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(pieces(&s), after);
    let mut reopened = Session::new(solidcraft_doc::format::read(&saved).unwrap());
    reopened.execute("sketch.edit", &json!({"sketch": sketch})).unwrap();
    assert_eq!(pieces(&reopened), after);
    run_schema(&mut reopened, "sketch.spline.biarc.edit", json!({"curve": id, "ratios": [0.5, 0.5]}));
    assert_eq!(pieces(&reopened), before);
    reopened.execute("sketch.delete", &json!({"entities": [member]})).unwrap();
    let sk = reopened.doc.sketch(sketch).unwrap();
    assert!(sk.biarc_splines.is_empty() && sk.curves.is_empty());
}

#[test]
fn biarc_span_edit_persists_modes_and_preserves_the_legacy_ratio_command() {
    use cad_values::{Seg2, Vec2};
    use solidcraft_geom::prelude::*;
    use solidcraft_sketch::BiarcSpanMode;

    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let spline = s
        .execute(
            "sketch.spline.biarc",
            &json!({"nodes": [
                {"point": [0, 0], "tangent": [1, 0]},
                {"point": [12, 4], "tangent": [0, 1]},
                {"point": [12, 16], "tangent": [0, 1]}
            ]}),
        )
        .unwrap();
    assert_eq!(spline["modes"], json!(["auto", "auto"]));
    let edit = "sketch.spline.biarc.edit";
    let member = &spline["curves"][0];
    let id = &spline["curve"];
    let edited = s.execute(edit, &json!({"curve": member, "span": 0, "mode": "straight_start", "ratio": 0.25})).unwrap();
    let schema = output_schema_for::<BiarcSplineResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &edited), "{edited}");
    assert_eq!(edited["modes"], json!(["straight_start", "auto"]));
    assert_eq!(edited["ratios"], json!([0.25, 0.5]));
    assert_eq!(edited["curves"], spline["curves"]);
    let sk = s.doc.sketch(sketch).unwrap();
    let index = sk.curve_index(member.as_str().unwrap()).unwrap();
    let [piece]: [Seg2; 1] = sk.exact_pieces(index).try_into().unwrap();
    assert!(matches!(piece, Seg2::Line { .. }));
    assert!(piece.end().dist(Vec2::new(8.0, 0.0)) < 1e-12);

    let saved = s.doc.to_json();
    for invalid in [
        json!({"curve": id, "span": 0, "mode": "straight_end"}),
        json!({"curve": id, "span": 0, "mode": "circle"}),
        json!({"curve": id, "span": 2, "mode": "auto"}),
        json!({"curve": id, "span": 0, "mode": "auto", "ratios": [0.5, 0.5]}),
        json!({"curve": id, "span": 0}),
        json!({"curve": id, "ratio": 0.2}),
    ] {
        assert!(s.execute(edit, &invalid).is_err(), "{invalid}");
        assert_eq!(s.doc.to_json(), saved);
    }
    let mut reopened = Session::new(solidcraft_doc::format::read(&saved).unwrap());
    reopened.execute("sketch.edit", &json!({"sketch": sketch})).unwrap();
    let sk = reopened.doc.sketch(sketch).unwrap();
    assert_eq!(sk.biarc_spline(id.as_str().unwrap()).unwrap().spans[0].mode, BiarcSpanMode::StraightStart);
    let ratios = reopened.execute(edit, &json!({"curve": id, "ratios": [0.5, 0.75]})).unwrap();
    assert_eq!(ratios["modes"], edited["modes"]);
    assert_eq!(ratios["ratios"], json!([0.5, 0.75]));
    let reset = reopened.execute(edit, &json!({"curve": id, "span": 0, "mode": "auto"})).unwrap();
    assert_eq!(reset["modes"], spline["modes"]);
    assert_eq!(reset["curves"], spline["curves"]);
}

#[test]
fn a_biarc_semicircle_and_a_line_extrude_to_the_analytic_volume() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Biarc profile"})).unwrap();
    let output = s
        .execute("sketch.spline.biarc", &json!({"nodes": [{"point": [-10, 0], "tangent": [0, 1]}, {"point": [10, 0], "tangent": [0, -1]}]}))
        .unwrap();
    let first = output["curves"][0].as_str().unwrap();
    let last = output["curves"][1].as_str().unwrap();
    s.execute("sketch.line", &json!({"points": [format!("{last}.end"), format!("{first}.start")], "infer": false})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": "Biarc profile", "distance": 5})).unwrap();
    let measured = s.execute("inspect.measure", &json!({})).unwrap();
    let volume = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 250.0 * std::f64::consts::PI).abs() < 0.05, "{measured}");
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("sketch.spline.reverse", json!({"curve": 5})),
        ("sketch.spline.reverse", json!({"curve": null})),
        ("sketch.spline.reverse", json!({"curve": "nope"})),
        ("sketch.spline.reverse", json!({"curve": "l1"})),
        ("sketch.spline.remove_point", json!({"curve": 5, "point": "p1"})),
        ("sketch.spline.remove_point", json!({"curve": "nope", "point": "p1"})),
        ("sketch.spline.remove_point", json!({"curve": "l1", "point": 3})),
        ("sketch.spline.remove_point", json!({"curve": "l1"})),
        ("sketch.spline.insert_point", json!({"curve": 5, "at": [10, 6]})),
        ("sketch.spline.insert_point", json!({"curve": "l1", "at": "nope"})),
        ("sketch.spline.insert_point", json!({"curve": "l1", "at": [10, 6]})),
        ("sketch.spline.insert_point", json!({"curve": "nope", "at": [10, 6]})),
        ("sketch.spline.insert_point", json!({"curve": "l1", "at": [10, 6], "end": "middle"})),
        ("sketch.spline.insert_point", json!({"curve": "l1", "at": [10, 6], "end": 4})),
    ]);
}

/// What the check words for itself, and what the handler keeps. A missing `curve` and a call that is
/// not an object are the two cases where only the wording moves (#16085).
#[test]
fn the_check_words_its_own_refusals() {
    let messages = |p: Value| crate::schema::issues("sketch.spline.insert_point", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    let refusal = |level: ParamCheck, p: Value| {
        let mut s = Session { param_check: level, ..Session::default() };
        // A sketch to edit: with none, the handler stops at the sketch before it reads `curve`.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("sketch.create: {e}"));
        s.execute("sketch.spline.insert_point", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} should be refused"))
    };
    // The handler's message, in both modes.
    for (p, message) in [
        (json!({"curve": 5, "at": [10, 6]}), "`curve` must be a spline id"),
        (json!({"curve": null, "at": [10, 6]}), "`curve` must be a spline id"),
        (json!({"curve": "s1", "at": "nope"}), "`at` must be a point [x, y] of numbers (each below 1e9 in size)"),
        (json!({"curve": "s1", "at": [10]}), "`at` must be a point [x, y] of numbers (each below 1e9 in size)"),
        (json!({"curve": "s1", "at": [10, 6], "end": "middle"}), "`end` must be start or end"),
        (json!({"curve": "s1", "at": [10, 6], "end": 4}), "`end` must be start or end"),
    ] {
        assert_eq!(messages(p.clone()), [message], "{p}");
        for level in ParamCheck::ALL {
            assert!(refusal(level, p.clone()).contains(message), "{p} at {level:?}");
        }
    }
    // A call the handler takes is nothing the check names: `end: null` is as left out there too.
    for p in [
        json!({"curve": "s1", "at": [10, 6]}),
        json!({"curve": "s1", "at": { "x": 10, "y": 6 }, "end": null}),
        json!({"curve": "s1", "at": [10, 6], "end": "start"}),
    ] {
        assert!(messages(p.clone()).is_empty(), "{p}");
    }
    // The check's own words. An unknown key is named twice: by the key check, which comes first,
    // and by the reader, which refuses keys the type does not have.
    let unknown = messages(json!({"curve": "s1", "at": [10, 6], "nope": 1}));
    assert_eq!(unknown.first().map(String::as_str), Some("unknown key `nope`"), "{unknown:?}");
    assert_eq!(messages(json!([])), ["parameters must be an object"]);
    // A missing `curve` is the one key whose wording moves: the handler's message with the check
    // off, the check's in strict, as for the four sibling spline commands.
    assert_eq!(refusal(ParamCheck::Off, json!({"at": [10, 6]})), "invalid parameters for `sketch.spline.insert_point`: `curve` must be a spline id");
    assert_eq!(refusal(ParamCheck::Strict, json!({"at": [10, 6]})), "invalid parameters for `sketch.spline.insert_point`: `curve` is required");
    assert!(refusal(ParamCheck::Strict, json!([])).contains("parameters must be an object"));
    assert!(refusal(ParamCheck::Off, json!([])).contains("`at` must be a point [x, y] of numbers (each below 1e9 in size)"));
}

/// A real spline given a point between its neighbours, and a new end: the answer is the new point's
/// id, the spline it was given and the solve, and it matches the output schema. An unknown key only
/// adds `param_warnings`, as for the other spline edits.
#[test]
fn spline_insert_point_reply_matches_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let c = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0]]}));
    let spline = c["curves"][0].as_str().unwrap_or_else(|| panic!("{c}")).to_string();
    let schema = output_schema_for::<SplineInsertPointResult>();
    let schema = schema.as_value();

    // A place between two fit points, never one the curve already runs through: the handler refuses
    // a point that is already there.
    let r = run(&mut s, "sketch.spline.insert_point", json!({"curve": spline, "at": [15, 3]}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    assert_eq!(r["curve"], json!(spline), "the reply names the spline it was given");
    let middle = r["point"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    let r = run(&mut s, "sketch.spline.insert_point", json!({"curve": spline, "at": [30, 5], "end": "end", "unknown": 1}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    assert_ne!(r["point"], json!(middle), "the new end is a second new point");
    assert_eq!(
        run(&mut s, "sketch.spline.insert_point", json!({"curve": spline, "at": [5, 2], "end": null}))["curve"],
        json!(spline),
        "`end: null` is as left out"
    );
}

#[test]
fn spline_remove_point_reply_matches_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let c = run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 0], [10, 5], [20, 0], [30, 5], [40, 0]]}));
    let spline = c["curves"][0].as_str().unwrap_or_else(|| panic!("{c}")).to_string();
    let schema = output_schema_for::<SplineRemovePointResult>();
    let schema = schema.as_value();
    let r = run(&mut s, "sketch.spline.remove_point", json!({"curve": spline, "point": format!("{spline}.start")}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    let r = run(&mut s, "sketch.spline.remove_point", json!({"curve": spline, "point": format!("{spline}.end"), "unknown": 1}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
}

#[test]
fn spline_reverse_reply_matches_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let c = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0]]}));
    let spline = c["curves"][0].as_str().unwrap_or_else(|| panic!("{c}")).to_string();
    let schema = output_schema_for::<SplineReverseResult>();
    let schema = schema.as_value();
    let r = run(&mut s, "sketch.spline.reverse", json!({"curve": spline}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    let r = run(&mut s, "sketch.spline.reverse", json!({"curve": spline, "unknown": 1}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
}

#[test]
fn construction_line_contracts_and_replies_match() {
    use super::{ConstructionLineParams, ConstructionLineResult};
    assert_keys(
        input_schema_for::<ConstructionLineParams>(),
        &["alternate", "angle", "at", "construction", "curve", "curve2", "length", "mode", "near", "offset", "sketch", "solution", "through"],
    );
    let schema = output_schema_for::<ConstructionLineResult>();
    let schema = schema.as_value();
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
    for (id, p) in [
        ("sketch.construction_line", json!({"at":[0,0],"through":[5,5]})),
        ("sketch.construction_line.horizontal", json!({"at":[0,10]})),
        ("sketch.construction_line.angle", json!({"at":[10,10],"angle":30})),
        ("sketch.construction_line.vertical", json!({"at":[20,0],"length":"12 mm","near":[20,-5]})),
    ] {
        let r = s.execute(id, &p).unwrap();
        assert!(conforms(schema, schema, &r), "{r}");
    }
    assert!(s.execute("sketch.construction_line", &json!({"at":[0,0],"mode":"unknown"})).is_err());
}

// ---------------------------------------------------------------------------------------------
// The creation commands (#12550)

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A session at `level` editing a sketch with two lines meeting at (40, 0), a circle and a text.
fn drawing(level: ParamCheck) -> Session {
    let mut s = Session { param_check: level, ..Session::default() };
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
    run(&mut s, "sketch.text", json!({"text": "Hi", "at": [0, 40]}));
    s
}

/// The link of the text `drawing` makes.
fn text_link() -> String {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
    run(&mut s, "sketch.text", json!({"text": "Hi", "at": [0, 40]}))["link"].as_str().unwrap_or_default().to_string()
}

/// Like `assert_strict_keeps_todays_errors`, in a sketch being edited: the calls whose refusal
/// depends on the design (a point or curve that isn't there), or that the handler reaches only
/// after it has found its sketch.
fn assert_strict_keeps_todays_errors_in_a_sketch(cases: &[(&str, Value)]) {
    for (id, p) in cases {
        let error = |level: ParamCheck| drawing(level).execute(id, p).err().map(|e| e.to_string());
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    }
}

fn matches(schema: schemars::Schema, r: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
}

fn issues(id: &str, p: Value) -> Vec<String> {
    crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect()
}

#[test]
fn creation_schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<MidpointLineParams>(), &["construction", "end", "mid", "sketch"]);
    assert_keys(input_schema_for::<ArcTangentParams>(), &["curve", "direction", "end", "sketch", "start"]);
    assert_keys(input_schema_for::<TwoTangentCircleParams>(), &["curves", "diameter", "near", "radius", "sketch"]);
    assert_keys(input_schema_for::<ThreeTangentCircleParams>(), &["curves", "near", "sketch"]);
    assert_keys(input_schema_for::<SlotCenterPointParams>(), &["center", "connect", "end", "sketch", "width"]);
    assert_keys(input_schema_for::<ArcSlotThreePointParams>(), &["end", "sketch", "start", "through", "width"]);
    assert_keys(input_schema_for::<ArcSlotCenterParams>(), &["center", "end", "sketch", "start", "sweep", "width"]);
    assert_keys(input_schema_for::<EllipseParams>(), &["axes", "center", "construction", "major", "minor", "minor_radius", "sketch"]);
    assert_keys(input_schema_for::<FitPointSplineParams>(), &["construction", "periodic", "points", "sketch"]);
    assert_keys(input_schema_for::<ControlPointSplineParams>(), &["construction", "control_polygon", "periodic", "points", "sketch"]);
    assert_keys(input_schema_for::<ControlPointDegreeSplineParams>(), &["construction", "control_polygon", "degree", "periodic", "points", "sketch"]);
    assert_keys(input_schema_for::<ConicParams>(), &["apex", "construction", "end", "rho", "sketch", "start"]);
    assert_keys(input_schema_for::<BlendCurveParams>(), &["a", "b", "construction", "continuity", "sketch"]);
    assert_keys(input_schema_for::<CenterlineParams>(), &["curves", "sketch", "value"]);
    assert_keys(input_schema_for::<InfiniteLineParams>(), &["curves", "sketch", "value"]);
    // The texts go into the sketch being edited; `sketch` only picks what `created` compares.
    assert_keys(
        input_schema_for::<SketchTextParams>(),
        &[
            "align",
            "angle",
            "at",
            "bold",
            "color",
            "font",
            "height",
            "italic",
            "letter_spacing",
            "line_spacing",
            "path",
            "reverse",
            "sketch",
            "text",
            "text_expression",
            "vertical_align",
        ],
    );
    assert_keys(
        input_schema_for::<EditTextParams>(),
        &[
            "align",
            "angle",
            "at",
            "bold",
            "color",
            "edits",
            "entity",
            "font",
            "height",
            "italic",
            "letter_spacing",
            "line_spacing",
            "link",
            "live",
            "path",
            "reverse",
            "sketch",
            "text",
            "text_expression",
            "vertical_align",
        ],
    );
    // Every command has a contract and an output schema, and the edit's items too.
    for id in [
        "sketch.arc.tangent",
        "sketch.blend_curve",
        "sketch.centerline",
        "sketch.circle.three_tangent",
        "sketch.circle.two_tangent",
        "sketch.conic",
        "sketch.edit_text",
        "sketch.ellipse",
        "sketch.infinite",
        "sketch.line.midpoint",
        "sketch.slot.arc_center",
        "sketch.slot.arc_three_point",
        "sketch.slot.center_point",
        "sketch.spline.control_point",
        "sketch.spline.control_point_5",
        "sketch.spline.fit_point",
        "sketch.spline.insert_point",
        "sketch.text",
    ] {
        let c = crate::cmd::find_command(id).unwrap_or_else(|| panic!("{id}"));
        assert!(c.contract.is_some() && c.output.is_some(), "{id}");
    }
    assert_eq!(solidcraft_sketch::MAX_SPLINE_POINTS, 500, "the handler's message and the type's say 500");
}

/// The calls the handlers refuse before they look at a sketch: strict gives their messages.
#[test]
fn a_minor_radius_outside_the_limits_is_named_as_out_of_range_not_as_not_positive() {
    for strict in [false, true] {
        let level = if strict { ParamCheck::Strict } else { ParamCheck::Off };
        let mut s = Session { param_check: level, ..Session::default() };
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("sketch.create: {e}"));
        for r in [0.0, -3.0, 1e-10, 1e8, 1e12] {
            let e = s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [10, 0], "minor_radius": r})).unwrap_err().to_string();
            if r <= 0.0 {
                assert!(e.contains("the minor radius must be positive"), "strict {strict}, {r}: {e}");
            } else {
                assert!(e.contains("the minor radius must be between 1e-9 and 1e8"), "strict {strict}, {r}: {e}");
            }
        }
    }
}

#[test]
fn strict_keeps_todays_errors_before_the_sketch() {
    let long = "x".repeat(solidcraft_sketch::MAX_TEXT_CHARS + 1);
    let at = json!([0, 0]);
    assert_strict_keeps_todays_errors(&[
        ("sketch.line.midpoint", json!({})),
        ("sketch.line.midpoint", json!({"mid": [1, 1]})),
        ("sketch.line.midpoint", json!({"mid": [1, 1], "end": 5})),
        ("sketch.line.midpoint", json!({"mid": [1, 1], "end": null})),
        ("sketch.line.midpoint", json!({"mid": [1, 1], "end": [1]})),
        ("sketch.arc.tangent", json!({"start": "l1.end"})),
        ("sketch.arc.tangent", json!({"start": "l1.end", "end": true})),
        ("sketch.arc.tangent", json!({"start": "l1.end", "end": null})),
        ("sketch.circle.two_tangent", json!({})),
        ("sketch.circle.two_tangent", json!({"radius": true})),
        ("sketch.circle.two_tangent", json!({"radius": "  "})),
        ("sketch.circle.two_tangent", json!({"diameter": "5"})),
        ("sketch.circle.two_tangent", json!({"radius": 5})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": "x"})),
        ("sketch.circle.two_tangent", json!({"diameter": 5, "near": null})),
        ("sketch.circle.three_tangent", json!({})),
        ("sketch.circle.three_tangent", json!({"near": [1]})),
        ("sketch.slot.center_point", json!({})),
        ("sketch.slot.center_point", json!({"center": [0, 0]})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0]})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": 0})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": -2})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": "nope"})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": true})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": null})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5], "width": 2})),
        ("sketch.slot.arc_three_point", json!({})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [1, 1]})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [1, 1], "end": [2, 0]})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [1, 1], "end": [2, 0], "width": 0})),
        ("sketch.slot.arc_center", json!({})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0]})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "end": true})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "sweep": "x"})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "sweep": null})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "sweep": 1e9})),
        ("sketch.ellipse", json!({})),
        ("sketch.ellipse", json!({"center": [0, 0]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": true})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [1]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 0})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": -3})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 1e8})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": "  "})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": true})),
        ("sketch.ellipse", json!({"center": ["", 0], "major": [10, 0], "minor_radius": 3})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 3, "axes": "yes"})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [1, 1], "axes": 0})),
        ("sketch.conic", json!({"rho": 0})),
        ("sketch.conic", json!({"rho": 1})),
        ("sketch.conic", json!({"rho": -2})),
        ("sketch.conic", json!({"rho": 1e-7})),
        ("sketch.spline.fit_point", json!({"periodic": "yes"})),
        ("sketch.spline.fit_point", json!({"periodic": null})),
        ("sketch.spline.fit_point", json!({"periodic": 1, "points": [[0, 0], [1, 1]]})),
        ("sketch.spline.control_point", json!({"periodic": true, "points": [[0, 0], [1, 1]]})),
        ("sketch.spline.control_point", json!({"periodic": null})),
        // #12323: a degree that is not a whole number from 1 to 9.
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": 0})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": 10})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": -1})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": 2.5})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": 6.0})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": "6"})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": true})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": 1e300})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": [3]})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [1, 1]], "degree": null})),
        ("sketch.spline.control_point_5", json!({"periodic": true})),
        ("sketch.blend_curve", json!({"continuity": "g9"})),
        ("sketch.blend_curve", json!({"continuity": "g0"})),
        ("sketch.blend_curve", json!({"continuity": 5})),
        ("sketch.blend_curve", json!({"continuity": true})),
        ("sketch.centerline", json!({})),
        ("sketch.centerline", json!({"curves": []})),
        ("sketch.centerline", json!({"curves": null})),
        ("sketch.centerline", json!({"curves": 5})),
        ("sketch.centerline", json!({"curves": [1]})),
        ("sketch.centerline", json!({"curves": ["l1", true]})),
        ("sketch.infinite", json!({})),
        ("sketch.infinite", json!({"curves": []})),
        ("sketch.infinite", json!({"curves": {"a": 1}})),
        ("sketch.text", json!({})),
        ("sketch.text", json!({"at": null})),
        ("sketch.text", json!({"at": [1], "text": "x"})),
        ("sketch.text", json!({"at": [1, 2, 3], "text": "x"})),
        ("sketch.text", json!({"at": "x", "text": "x"})),
        ("sketch.text", json!({"at": [1, true], "text": "x"})),
        ("sketch.text", json!({"at": ["", 1], "text": "x"})),
        ("sketch.text", json!({"at": {"x": "w", "y": 1}, "text": "x"})),
        ("sketch.text", json!({"at": ["no_such_parameter", 1], "text": "x"})),
        ("sketch.text", json!({"at": at})),
        ("sketch.text", json!({"at": at, "text": ""})),
        ("sketch.text", json!({"at": at, "text": "  \n "})),
        ("sketch.text", json!({"at": at, "text": 5})),
        ("sketch.text", json!({"at": at, "text": long})),
        ("sketch.text", json!({"at": at, "text_expression": 5})),
        ("sketch.text", json!({"at": at, "text": "x", "text_expression": "'y'"})),
        ("sketch.text", json!({"at": at, "text": 5, "text_expression": 6})),
        ("sketch.text", json!({"at": at, "text": "x", "height": 0})),
        ("sketch.text", json!({"at": at, "text": "x", "height": 1e5})),
        ("sketch.text", json!({"at": at, "text": "x", "height": true})),
        ("sketch.text", json!({"at": at, "text": "x", "height": " "})),
        ("sketch.text", json!({"at": at, "text": "x", "height": "no_such_parameter"})),
        ("sketch.text", json!({"at": at, "text": "x", "angle": []})),
        ("sketch.text", json!({"at": at, "text": "x", "angle": 1e9})),
        ("sketch.text", json!({"at": at, "text": "x", "font": 5})),
        ("sketch.text", json!({"at": at, "text": "x", "font": "No Such Font Family 12345"})),
        ("sketch.text", json!({"at": at, "text": "x", "bold": "yes"})),
        ("sketch.text", json!({"at": at, "text": "x", "italic": 1})),
        ("sketch.text", json!({"at": at, "text": "x", "reverse": []})),
        ("sketch.text", json!({"at": at, "text": "x", "align": "up"})),
        ("sketch.text", json!({"at": at, "text": "x", "align": 5})),
        ("sketch.text", json!({"at": at, "text": "x", "vertical_align": "left"})),
        ("sketch.text", json!({"at": at, "text": "x", "vertical_align": 5})),
        ("sketch.text", json!({"at": at, "text": "x", "letter_spacing": "wide"})),
        ("sketch.text", json!({"at": at, "text": "x", "line_spacing": 0})),
        ("sketch.text", json!({"at": at, "text": "x", "line_spacing": "1 - 1"})),
        ("sketch.text", json!({"at": at, "text": "x", "line_spacing": "no_such_parameter"})),
        ("sketch.text", json!({"at": at, "text": "x", "path": 5})),
    ]);
}

/// The calls that need the design to be refused, or that the handlers refuse once they have
/// found their sketch: strict gives their messages.
#[test]
fn strict_keeps_todays_errors_in_a_sketch() {
    let at = json!([0, 0]);
    // The text `drawing` made.
    let t = text_link();
    assert_strict_keeps_todays_errors_in_a_sketch(&[
        ("sketch.line.midpoint", json!({"end": [1, 1]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": null})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": 5})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [1]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [1, true]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": ["", 1]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": ["no_such_parameter", 1]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": {"ref": 5}})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": {"vertex": [1, 2]}})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": "no_such_point"})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [1, 1]})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [3, 3], "sketch": true})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [3, 3], "sketch": -1})),
        ("sketch.line.midpoint", json!({"end": [1, 1], "mid": [3, 3], "sketch": 4096})),
        ("sketch.arc.tangent", json!({"end": [1, 1]})),
        ("sketch.arc.tangent", json!({"end": [1, 1], "start": null})),
        ("sketch.arc.tangent", json!({"end": [1, 1], "start": 5})),
        ("sketch.arc.tangent", json!({"end": [1, 1], "start": {"at": 5}})),
        ("sketch.arc.tangent", json!({"end": [1, 1], "start": "on:l1:5,0"})),
        ("sketch.arc.tangent", json!({"end": "no_such_point", "start": "l1.end"})),
        ("sketch.arc.tangent", json!({"end": [50, 20], "start": "l1.end", "curve": "no_such_curve"})),
        ("sketch.arc.tangent", json!({"end": [50, 0], "start": "l1.end"})),
        ("sketch.arc.tangent", json!({"end": [50, 20], "start": "l1.end", "direction": "backwards"})),
        ("sketch.arc.tangent", json!({"end": [50, 20], "start": "l1.end", "direction": 5})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10]})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": null})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": ["l1"]})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": 5})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": [1, 2]})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": ["l1", true]})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": ["l1", "l1", "l2"]})),
        ("sketch.circle.two_tangent", json!({"radius": 5, "near": [20, 10], "curves": ["l1", "no_such_curve"]})),
        ("sketch.circle.two_tangent", json!({"radius": "no_such_parameter", "near": [20, 10], "curves": ["l1", "l2"]})),
        ("sketch.circle.two_tangent", json!({"radius": 0, "near": [20, 10], "curves": ["l1", "l2"]})),
        ("sketch.circle.three_tangent", json!({"near": [20, 10]})),
        ("sketch.circle.three_tangent", json!({"near": [20, 10], "curves": ["l1", "l2"]})),
        ("sketch.circle.three_tangent", json!({"near": [20, 10], "curves": {}})),
        ("sketch.circle.three_tangent", json!({"near": [20, 10], "curves": ["l1", "l2", "no_such_curve"]})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [0, 0], "width": 2})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [5, 0], "width": 2, "sketch": [1]})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [1, 0], "end": [2, 0], "width": 1})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [1, 1], "end": [2, 0], "width": 30})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [0, 0], "width": 1, "sweep": 90})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "sweep": 0})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [5, 0], "width": 1, "end": [0, 0]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [0, 0], "minor_radius": 3})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [20, 0]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 3, "sketch": 4096})),
        ("sketch.conic", json!({"end": [2, 0], "apex": [1, 1]})),
        ("sketch.conic", json!({"start": null, "end": [2, 0], "apex": [1, 1]})),
        ("sketch.conic", json!({"start": [0, 0], "end": 5, "apex": [1, 1]})),
        ("sketch.conic", json!({"start": [0, 0], "end": [2, 0]})),
        ("sketch.conic", json!({"start": "l1.start", "end": "l1.start", "apex": [1, 1]})),
        ("sketch.conic", json!({"start": [0, 0], "end": [2, 0], "apex": "no_such_point"})),
        ("sketch.conic", json!({"start": [0, 0], "end": [2, 0], "apex": "x:l1+l1:1,1"})),
        ("sketch.spline.fit_point", json!({})),
        ("sketch.spline.fit_point", json!({"points": 5})),
        ("sketch.spline.fit_point", json!({"points": null})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0]]})),
        ("sketch.spline.fit_point", json!({"points": vec![json!([0, 1]); 501]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], 5]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [1, 1], {"at": "x"}]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [0, 0]]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [1, 1]], "sketch": true})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], "no_such_point"]})),
        ("sketch.spline.control_point_5", json!({"points": [[0, 0], [1, 1], ["", 3]]})),
        ("sketch.blend_curve", json!({"b": "l2.end"})),
        ("sketch.blend_curve", json!({"a": "l1.end"})),
        ("sketch.blend_curve", json!({"a": null, "b": "l2.end"})),
        ("sketch.blend_curve", json!({"a": "l1.end", "b": 5})),
        ("sketch.blend_curve", json!({"a": "l1.end", "b": "l1.end"})),
        ("sketch.blend_curve", json!({"a": [1, 1], "b": "l2.end"})),
        ("sketch.blend_curve", json!({"a": "no_such_point", "b": "l2.end"})),
        ("sketch.blend_curve", json!({"a": "l1.end", "b": "l2.end", "continuity": "g5"})),
        ("sketch.centerline", json!({"curves": ["no_such_curve"]})),
        ("sketch.centerline", json!({"curves": ["c1"]})),
        ("sketch.infinite", json!({"curves": ["l1", "c1"]})),
        ("sketch.infinite", json!({"curves": ["no_such_curve"]})),
        ("sketch.text", json!({"at": at, "text": "x", "path": "no_such_curve"})),
        ("sketch.text", json!({"at": at, "text": "x", "path": t})),
        ("sketch.edit_text", json!({})),
        ("sketch.edit_text", json!({"link": 5})),
        ("sketch.edit_text", json!({"link": null, "entity": null})),
        ("sketch.edit_text", json!({"link": "no_such_link"})),
        ("sketch.edit_text", json!({"entity": "no_such_curve"})),
        ("sketch.edit_text", json!({"entity": "l1"})),
        ("sketch.edit_text", json!({"link": t, "text": 5})),
        ("sketch.edit_text", json!({"link": t, "text": ""})),
        ("sketch.edit_text", json!({"link": t, "text": "x", "text_expression": "'y'"})),
        ("sketch.edit_text", json!({"link": t, "text_expression": 5})),
        ("sketch.edit_text", json!({"link": t, "at": [1]})),
        ("sketch.edit_text", json!({"link": t, "at": "x"})),
        ("sketch.edit_text", json!({"link": t, "height": -1})),
        ("sketch.edit_text", json!({"link": t, "height": []})),
        ("sketch.edit_text", json!({"link": t, "angle": {}})),
        ("sketch.edit_text", json!({"link": t, "font": false})),
        ("sketch.edit_text", json!({"link": t, "bold": "no"})),
        ("sketch.edit_text", json!({"link": t, "align": "middle"})),
        ("sketch.edit_text", json!({"link": t, "vertical_align": "left"})),
        ("sketch.edit_text", json!({"link": t, "letter_spacing": true})),
        ("sketch.edit_text", json!({"link": t, "line_spacing": -1})),
        ("sketch.edit_text", json!({"link": t, "path": 3})),
        ("sketch.edit_text", json!({"edits": []})),
        ("sketch.edit_text", json!({"edits": "t1"})),
        ("sketch.edit_text", json!({"edits": {"link": t}})),
        ("sketch.edit_text", json!({"edits": [5]})),
        ("sketch.edit_text", json!({"edits": [{}]})),
        ("sketch.edit_text", json!({"edits": [{"link": t}, {"link": "no_such_link"}]})),
        ("sketch.edit_text", json!({"edits": [{"link": t, "text": 5}]})),
        ("sketch.edit_text", json!({"edits": [{"link": t, "at": [1, 2, 3]}]})),
        ("sketch.edit_text", json!({"edits": vec![json!({"link": t}); 1001]})),
        ("sketch.edit_text", json!({"edits": [{"link": t, "bold": 1}], "live": false})),
    ]);
}

/// Switching the Line tool between lines and arcs is the window's to do: the engine checks what
/// was asked and echoes it, in a sketch only, and leaves the design and its undo as they were.
#[test]
fn the_segment_kind_command_echoes_its_kind_without_editing_the_design() {
    assert_keys(input_schema_for::<SegmentKindParams>(), &["kind"]);
    let schema = output_schema_for::<SegmentKindResult>();
    let schema = schema.as_value();
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    assert!(s.execute("sketch.line.segment_kind", &json!({})).is_err(), "no sketch is open");
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("{e}"));
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    for (p, reply) in [(json!({}), json!({})), (json!({"kind": "line"}), json!({"kind": "line"})), (json!({"kind": "arc"}), json!({"kind": "arc"}))] {
        let r = s.execute("sketch.line.segment_kind", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(r, reply);
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
    let refused = s.execute("sketch.line.segment_kind", &json!({"kind": "circle"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("`kind` must be line or arc"), "{refused}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo), "nothing in the design changes");
}

/// A key the handler reads leniently (a wrong type read as left out) is a mistake the check
/// reports: the one place where strict refuses a call that runs today, as documented.
#[test]
fn wrong_types_the_handlers_ignore_are_reported() {
    for (id, p, message) in [
        ("sketch.conic", json!({"start": [0, 0], "end": [2, 0], "apex": [1, 1], "rho": "x"}), "`rho` must be a number between 0 and 1"),
        ("sketch.line.midpoint", json!({"mid": [0, 0], "end": [2, 0], "construction": "yes"}), "`construction` must be true or false"),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [2, 0], "width": 1, "connect": 1}), "`connect` must be true or false"),
        ("sketch.arc.tangent", json!({"start": "l1.end", "end": [2, 0], "curve": 5}), "`curve` must be text"),
        ("sketch.centerline", json!({"curves": ["l1"], "value": 1}), "`value` must be true or false"),
        ("sketch.edit_text", json!({"link": "t1", "live": 1}), "`live` must be true or false"),
    ] {
        assert_eq!(issues(id, p), [message], "{id}");
    }
}

/// Keys a handler reads only in some cases are checked only in those cases: a call that works
/// never gets a warning for the rest.
#[test]
fn keys_read_only_in_some_cases_are_checked_only_then() {
    let ok = |id: &str, p: Value| assert_eq!(issues(id, p.clone()), Vec::<String>::new(), "{id} {p}");
    let near = json!([20, 10]);
    // radius wins over diameter, whatever the diameter is; without a radius, a diameter does.
    ok("sketch.circle.two_tangent", json!({"radius": 5, "diameter": "wide", "near": near, "curves": ["l1", "l2"]}));
    ok("sketch.circle.two_tangent", json!({"radius": "r / 2", "diameter": null, "near": near, "curves": ["l1", "l2"]}));
    ok("sketch.circle.two_tangent", json!({"radius": true, "diameter": 10, "near": near, "curves": ["l1", "l2"]}));
    ok("sketch.circle.two_tangent", json!({"diameter": 10, "near": near, "curves": ["l1", "l2"]}));
    assert_eq!(
        issues("sketch.circle.two_tangent", json!({"diameter": "wide", "near": near, "curves": ["l1", "l2"]})),
        ["needs `radius` or `diameter`"]
    );
    // sweep wins over end, however end is written; without a sweep, end is read.
    let slot = |extra: Value| {
        let mut p = json!({"center": [0, 0], "start": [5, 0], "width": 1});
        p.as_object_mut().into_iter().for_each(|o| o.extend(extra.as_object().cloned().unwrap_or_default()));
        p
    };
    ok("sketch.slot.arc_center", slot(json!({"sweep": 90, "end": "nowhere"})));
    ok("sketch.slot.arc_center", slot(json!({"sweep": 90, "end": null})));
    ok("sketch.slot.arc_center", slot(json!({"end": [0, 5]})));
    assert_eq!(
        issues("sketch.slot.arc_center", slot(json!({"end": "nowhere"}))),
        ["`end` must be a point [x, y] of numbers (each below 1e9 in size)"]
    );
    assert_eq!(issues("sketch.slot.arc_center", slot(json!({"sweep": null, "end": [0, 5]}))), ["`sweep` must be finite degrees"]);
    // minor_radius wins over minor, an expression too, and a minor_radius that is neither a
    // number nor text is not read when there is a minor.
    let ellipse = |extra: Value| {
        let mut p = json!({"center": [0, 0], "major": [10, 0]});
        p.as_object_mut().into_iter().for_each(|o| o.extend(extra.as_object().cloned().unwrap_or_default()));
        p
    };
    ok("sketch.ellipse", ellipse(json!({"minor_radius": 3, "minor": "nowhere"})));
    ok("sketch.ellipse", ellipse(json!({"minor_radius": "w / 4", "minor": "nowhere"})));
    ok("sketch.ellipse", ellipse(json!({"minor_radius": true, "minor": [1, 1]})));
    ok("sketch.ellipse", ellipse(json!({"minor_radius": null, "minor": [1, 1]})));
    ok("sketch.ellipse", ellipse(json!({"minor": {"x": 1, "y": 1}})));
    assert_eq!(issues("sketch.ellipse", ellipse(json!({"minor_radius": true, "minor": "x"}))), ["needs `minor` [x,y] or `minor_radius`"]);
    // Outside `edits` a text edit reads its own keys; with `edits` it reads only `edits` (and `live`).
    ok("sketch.edit_text", json!({"edits": [{"link": "t1"}], "link": 5, "text": 7, "at": "no", "bold": "yes"}));
    ok("sketch.edit_text", json!({"edits": null, "link": "t1", "text": "x"}));
    assert_eq!(issues("sketch.edit_text", json!({"edits": [{"entity": "c1", "bold": "yes"}]})), ["`bold` must be true or false"]);
    // A link that isn't text is read as left out when there is an entity, and the entity as left out when there is a link.
    ok("sketch.edit_text", json!({"link": 5, "entity": "l1"}));
    ok("sketch.edit_text", json!({"link": "t1", "entity": 5}));
    assert_eq!(issues("sketch.edit_text", json!({"link": 5, "entity": 5})), ["give `link` or `entity`"]);
    // The texts of a single edit read their own `at` as null: kept.
    ok("sketch.edit_text", json!({"link": "t1", "at": null, "height": null, "text": null}));
    // A text on a path: `at` is checked all the same, as the handler does.
    assert_eq!(issues("sketch.text", json!({"text": "x", "at": null})), [crate::cmd::AT_MUST]);
    ok("sketch.text", json!({"text": "x", "at": [0, 0], "sketch": 4}));
    ok("sketch.edit_text", json!({"link": "t1", "sketch": "S"}));
}

/// Every form of every creation command runs in warn without warnings, replies as its output
/// schema says, and a misspelt key gets its warning while the reply still matches.
#[test]
fn creation_replies_match_the_output_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "parameters.add", json!({"name": "tall", "expression": "6 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for points in [[[0, 0], [40, 0]], [[40, 0], [40, 30]], [[40, 30], [0, 30]]] {
        run(&mut s, "sketch.line", json!({"points": points}));
    }
    let run_ok = |s: &mut Session, id: &str, p: Value| {
        let r = run(s, id, p.clone());
        assert!(r.get("param_warnings").is_none(), "{id} {p}: {r}");
        r
    };
    let drawn = |s: &mut Session, id: &str, p: Value| {
        let r = run_ok(s, id, p);
        let slot = id == "sketch.slot.center_point";
        matches(if slot { output_schema_for::<crate::schema::sketch_shapes::SlotResult>() } else { output_schema_for::<DrawResult>() }, &r);
        let expected: std::collections::BTreeSet<String> = if slot {
            ["centre_line", "constraints", "created", "curves", "middle", "sketch"].map(String::from).into()
        } else {
            ["constraints", "created", "curves", "sketch"].map(String::from).into()
        };
        assert_eq!(r.as_object().map(|o| o.keys().cloned().collect::<std::collections::BTreeSet<_>>()), Some(expected), "{r}");
        r
    };
    let near = json!([30, 10]);
    for p in [
        json!({"mid": [100, 5], "end": [110, 5]}),
        json!({"mid": [100, 15], "end": [110, 15], "construction": true}),
        json!({"mid": "l1.start", "end": [10, 10], "construction": null, "sketch": null}),
        json!({"mid": {"ref": "l1.end"}, "end": {"x": 50, "y": 10}}),
        json!({"mid": {"at": [100, 25]}, "end": [110, 25]}),
        json!({"mid": ["101 mm", "26"], "end": [111, 26]}),
        json!({"mid": "mid:l1", "end": [20, 10]}),
        json!({"mid": "on:l3:10,30", "end": [10, 20]}),
    ] {
        drawn(&mut s, "sketch.line.midpoint", p);
    }
    drawn(&mut s, "sketch.arc.tangent", json!({"start": "l2.end", "end": [60, 40], "curve": "l2", "direction": null}));
    drawn(&mut s, "sketch.circle.two_tangent", json!({"radius": 5, "near": near, "curves": ["l1", "l2"]}));
    drawn(&mut s, "sketch.circle.two_tangent", json!({"radius": "tall", "near": near, "curves": ["l1", "l2"]}));
    drawn(&mut s, "sketch.circle.two_tangent", json!({"diameter": 8, "near": near, "curves": ["l1", "l2"]}));
    drawn(&mut s, "sketch.circle.two_tangent", json!({"radius": 4, "diameter": "ignored", "near": near, "curves": ["l1", "l2"]}));
    drawn(&mut s, "sketch.circle.three_tangent", json!({"near": [25, 15], "curves": ["l1", "l2", "l3"]}));
    drawn(&mut s, "sketch.slot.center_point", json!({"center": [100, 100], "end": [110, 100], "width": 4}));
    drawn(&mut s, "sketch.slot.center_point", json!({"center": [100, 120], "end": [110, 120], "width": 4, "connect": false, "sketch": null}));
    for p in [
        json!({"start": [100, 0], "through": [110, 10], "end": [120, 0], "width": 2}),
        json!({"start": [130, 0], "through": [140, 10], "end": [150, 0], "width": 2, "sketch": null}),
    ] {
        let r = run_ok(&mut s, "sketch.slot.arc_three_point", p);
        matches(output_schema_for::<ArcSlotResult>(), &r);
        assert!(r["centre_arc"].is_string() && r["middle"].is_string(), "{r}");
    }
    for p in [
        json!({"center": [200, 0], "start": [210, 0], "end": [200, 10], "width": 2}),
        json!({"center": [200, 30], "start": [210, 30], "sweep": 90, "width": 2}),
        json!({"center": [200, 60], "start": [210, 60], "sweep": 90, "end": "nowhere", "width": 2}),
    ] {
        let r = run_ok(&mut s, "sketch.slot.arc_center", p);
        matches(output_schema_for::<ArcSlotResult>(), &r);
        assert!(r["centre_arc"].is_string() && r["middle"].is_string(), "{r}");
    }
    for p in [
        json!({"center": [300, 0], "major": [310, 0], "minor_radius": 4}),
        json!({"center": [300, 20], "major": [310, 20], "minor": [302, 24], "axes": false}),
        json!({"center": [300, 40], "major": [310, 40], "minor": [302, 44], "axes": null, "construction": true}),
        json!({"center": [300, 60], "major": [310, 60], "minor_radius": 4, "minor": "nowhere"}),
        json!({"center": [300, 80], "major": [310, 80], "minor_radius": true, "minor": {"x": 302, "y": 84}}),
        json!({"center": [300, 90], "major": ["310", 90], "minor_radius": "2 + 2"}),
    ] {
        drawn(&mut s, "sketch.ellipse", p);
    }
    drawn(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 50], [10, 60], [20, 50]]}));
    drawn(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 50], [40, 60], [50, 50], [45, 45]], "periodic": true, "construction": true}));
    drawn(&mut s, "sketch.spline.fit_point", json!({"points": ["l1.start", {"at": [10, 90]}, ["20 mm", 80]], "periodic": false}));
    drawn(&mut s, "sketch.spline.control_point", json!({"points": [[0, 110], [10, 120], [20, 110], [30, 120]], "periodic": false}));
    drawn(&mut s, "sketch.spline.control_point_5", json!({"points": [[0, 130], [10, 140], [20, 130], [30, 140], [40, 130], [50, 140]]}));
    drawn(&mut s, "sketch.conic", json!({"start": [0, 150], "end": [20, 150], "apex": [10, 160]}));
    drawn(&mut s, "sketch.conic", json!({"start": [30, 150], "end": [50, 150], "apex": [40, 160], "rho": 0.3, "construction": true}));
    drawn(&mut s, "sketch.blend_curve", json!({"a": "l1.start", "b": "l3.end"}));
    drawn(&mut s, "sketch.blend_curve", json!({"a": {"ref": "l1.end"}, "b": "l2.end", "continuity": " G2 "}));
    drawn(&mut s, "sketch.blend_curve", json!({"a": "l1.start", "b": "l2.end", "continuity": "", "sketch": null}));
    for (id, p) in [
        ("sketch.centerline", json!({"curves": ["l1"], "value": true})),
        ("sketch.centerline", json!({"curves": "l1", "value": null})),
        ("sketch.infinite", json!({"curves": ["l2", "l3"], "value": true, "sketch": null})),
        ("sketch.infinite", json!({"curves": "l2"})),
    ] {
        let r = run_ok(&mut s, id, p);
        matches(output_schema_for::<LineTypeResult>(), &r);
        assert_eq!(
            r.as_object().map(|o| o.keys().cloned().collect::<std::collections::BTreeSet<_>>()),
            Some(["changed", "created", "sketch"].map(String::from).into()),
            "{r}"
        );
    }
    // Sketch text: its forms, and its edits.
    let text = |s: &mut Session, p: Value| {
        let r = run_ok(s, "sketch.text", p);
        matches(output_schema_for::<TextResult>(), &r);
        r
    };
    let first = text(&mut s, json!({"text": "Hello\nthere", "at": [0, 200]}));
    assert!(first["guide"].is_null() && first.get("exprs").is_none(), "{first}");
    let link = first["link"].as_str().unwrap_or_default().to_string();
    text(
        &mut s,
        json!({"text": "Styled", "at": {"x": 50, "y": 200}, "height": 8, "angle": 10, "font": "", "bold": false, "italic": true, "reverse": false, "align": "Center", "letter_spacing": 0.5, "line_spacing": 1.2, "path": ""}),
    );
    text(&mut s, json!({"text": null, "text_expression": "'A' + 'B'", "at": [0, 220], "bold": null, "align": null, "path": null}));
    let expr = text(&mut s, json!({"text": "Param", "at": ["1 + 1", 230], "height": "tall", "angle": "30 deg"}));
    // An expression that names no parameter is the number it comes to.
    assert_eq!(expr["exprs"], json!({"height": "tall"}), "{expr}");
    for word in ["baseline", "top", "middle", "center", "centre", "bottom", " TOP "] {
        text(&mut s, json!({"text": "Up", "at": [0, 240], "vertical_align": word}));
    }
    let on_path = text(&mut s, json!({"text": "Curve", "at": [0, 0], "path": "l1", "align": " RIGHT ", "reverse": true}));
    assert_eq!(on_path["guide"], json!("l1"), "{on_path}");
    let other = text(&mut s, json!({"text": "Other", "at": [0, 260]}));
    let outline = other["curves"][0].clone();
    for p in [
        json!({"link": link, "text": "Changed"}),
        json!({"link": link, "at": [5, 205], "height": "tall", "angle": null, "font": null, "line_spacing": null}),
        json!({"entity": outline, "italic": true, "live": false}),
        json!({"link": link, "entity": 5, "text": "Same", "edits": null}),
        json!({"edits": [{"link": link, "text": "One"}, {"entity": outline, "height": 9}], "link": 5, "text": 7, "at": "ignored"}),
    ] {
        let r = run_ok(&mut s, "sketch.edit_text", p.clone());
        matches(output_schema_for::<EditTextResult>(), &r);
        assert!(r["edits"].is_array() == p.get("edits").is_some_and(|e| !e.is_null()), "{r}");
    }
    // A misspelt key runs in warn and says so; the reply still matches. Strict refuses it.
    let misspelt: [(&str, Value); 17] = [
        ("sketch.line.midpoint", json!({"mid": [100, 45], "end": [110, 45], "constrution": true})),
        ("sketch.arc.tangent", json!({"start": "l2.end", "end": [62, 42], "curv": "l2"})),
        ("sketch.circle.two_tangent", json!({"radious": 3, "diameter": 6, "near": near, "curves": ["l1", "l2"]})),
        ("sketch.circle.three_tangent", json!({"nere": 1, "near": [25, 15], "curves": ["l1", "l2", "l3"]})),
        ("sketch.slot.center_point", json!({"center": [100, 140], "end": [110, 140], "widht": 1, "width": 4})),
        ("sketch.slot.arc_three_point", json!({"start": [160, 0], "through": [170, 10], "end": [180, 0], "width": 2, "throgh": 1})),
        ("sketch.slot.arc_center", json!({"center": [200, 90], "start": [210, 90], "sweep": 90, "width": 2, "swep": 1})),
        ("sketch.ellipse", json!({"center": [300, 100], "major": [310, 100], "minor_radius": 4, "axs": false})),
        ("sketch.spline.fit_point", json!({"points": [[60, 50], [70, 60], [80, 50]], "periodc": true})),
        ("sketch.spline.control_point", json!({"points": [[60, 110], [70, 120], [80, 110]], "point": 1})),
        ("sketch.spline.control_point_5", json!({"points": [[60, 130], [70, 140], [80, 130], [90, 140], [100, 130], [110, 140]], "constructon": 1})),
        ("sketch.conic", json!({"start": [60, 150], "end": [80, 150], "apex": [70, 160], "rhoo": 0.4})),
        ("sketch.blend_curve", json!({"a": "l1.start", "b": "l3.end", "continuty": "g1"})),
        ("sketch.centerline", json!({"curves": ["l1"], "vlaue": true})),
        ("sketch.infinite", json!({"curves": ["l2"], "vlaue": true})),
        ("sketch.text", json!({"text": "Oops", "at": [0, 240], "hieght": 3})),
        ("sketch.edit_text", json!({"link": link, "txt": "x"})),
    ];
    for (id, p) in &misspelt {
        let r = s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(
            r["param_warnings"].as_array().is_some_and(|w| w.len() == 1 && w[0].as_str().is_some_and(|m| m.contains("unknown key"))),
            "{id}: {r}"
        );
    }
    s.param_check = ParamCheck::Strict;
    for (id, p) in &misspelt {
        let error = s.execute(id, p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains("unknown key"), "{id}: {error}");
    }
}

/// Each command's schemas describe it: a summary, and a description on every key.
#[test]
fn creation_schemas_are_described() {
    for id in [
        "sketch.arc.tangent",
        "sketch.blend_curve",
        "sketch.centerline",
        "sketch.circle.three_tangent",
        "sketch.circle.two_tangent",
        "sketch.conic",
        "sketch.edit_text",
        "sketch.ellipse",
        "sketch.infinite",
        "sketch.line.midpoint",
        "sketch.slot.arc_center",
        "sketch.slot.arc_three_point",
        "sketch.slot.center_point",
        "sketch.spline.control_point",
        "sketch.spline.control_point_5",
        "sketch.spline.fit_point",
        "sketch.spline.insert_point",
        "sketch.text",
    ] {
        let c = crate::cmd::find_command(id).unwrap_or_else(|| panic!("{id}"));
        let input = c.contract.map(|c| c.input_schema()).unwrap_or_else(|| panic!("{id}"));
        let input = input.as_value();
        assert!(input["description"].as_str().is_some_and(|d| d.len() > 20), "{id}: no summary");
        for (key, property) in input["properties"].as_object().into_iter().flatten() {
            assert!(property.get("description").is_some() || property.get("$ref").is_some(), "{id}: `{key}` has no description");
        }
        let output = (c.output.unwrap_or_else(|| panic!("{id}")))();
        assert!(
            output.as_value().get("properties").is_some() || output.as_value().get("oneOf").is_some() || output.as_value().get("anyOf").is_some(),
            "{id}"
        );
    }
}

/// The schemas ask for what the handlers can't do without, and take what they read.
#[test]
fn the_creation_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    takes(
        input_schema_for::<TwoTangentCircleParams>(),
        &[
            (json!({"radius": 5, "near": [1, 2], "curves": ["l1", "l2"]}), true),
            (json!({"diameter": 5, "near": {"x": 1, "y": 2}, "curves": ["l1", "l2"]}), true),
            (json!({"diameter": 5, "near": [1, 2], "curves": "l1"}), false),
            (json!({"radius": "r / 2", "near": [1, 2], "curves": ["l1", "l2"], "sketch": 3}), true),
            (json!({"near": [1, 2], "curves": ["l1", "l2"]}), false),
            (json!({"radius": 5, "curves": ["l1", "l2"]}), false),
            (json!({"radius": 5, "near": [1, 2]}), false),
            (json!({"radius": 5, "near": [1, 2], "curves": ["l1"]}), false),
            (json!({"radius": 5, "near": [1, 2], "curves": ["l1", "l2", "l3"]}), false),
        ],
    );
    takes(
        input_schema_for::<ArcSlotCenterParams>(),
        &[
            (json!({"center": [0, 0], "start": [5, 0], "width": 1, "sweep": 90}), true),
            (json!({"center": [0, 0], "start": [5, 0], "width": 1, "end": [0, 5]}), true),
            (json!({"center": [0, 0], "start": [5, 0], "width": 1}), false),
            (json!({"center": [0, 0], "start": [5, 0], "sweep": 90}), false),
            // A width is a number or an expression, as a circle's radius is (#15857); whether it
            // is positive is the handler's to say.
            (json!({"center": [0, 0], "start": [5, 0], "width": "slot_w / 2", "sweep": 90}), true),
            (json!({"center": [0, 0], "start": [5, 0], "width": true, "sweep": 90}), false),
        ],
    );
    takes(
        input_schema_for::<EllipseParams>(),
        &[
            (json!({"center": [0, 0], "major": [5, 0], "minor_radius": 2}), true),
            (json!({"center": [0, 0], "major": [5, 0], "minor": [1, 1], "axes": false}), true),
            (json!({"center": [0, 0], "major": [5, 0]}), false),
            (json!({"center": [0, 0], "minor_radius": 2}), false),
            (json!({"center": [0, 0], "major": [5, 0], "minor_radius": 0}), false),
            (json!({"center": ["w / 2", 0], "major": ["w", 0], "minor_radius": "w / 4"}), true),
            (json!({"center": [0, 0], "major": [5, 0], "minor_radius": true}), false),
        ],
    );
    takes(
        input_schema_for::<ConicParams>(),
        &[
            (json!({"start": [0, 0], "end": "l1.end", "apex": {"vertex": [1, 2, 3]}, "rho": 0.2}), true),
            (json!({"start": ["w / 2", 0], "end": {"ref": "p1"}, "apex": "mid:l1"}), true),
            (json!({"start": [0, 0], "end": [1, 0]}), false),
            (json!({"start": [0, 0], "end": [1, 0], "apex": [0, 1], "rho": 1}), false),
        ],
    );
    takes(
        input_schema_for::<FitPointSplineParams>(),
        &[
            (json!({"points": [[0, 0], [1, 1]], "periodic": true}), true),
            (json!({"points": [[0, 0]]}), false),
            (json!({"points": vec![json!([0, 0]); 501]}), false),
            (json!({"periodic": true}), false),
        ],
    );
    takes(
        input_schema_for::<ControlPointSplineParams>(),
        &[(json!({"points": [[0, 0], [1, 1]], "periodic": false}), true), (json!({"points": [[0, 0]]}), false)],
    );
    takes(
        input_schema_for::<ControlPointDegreeSplineParams>(),
        &[
            (json!({"points": [[0, 0], [1, 1]], "degree": 6, "periodic": false}), true),
            (json!({"points": [[0, 0], [1, 1]], "degree": 1}), true),
            (json!({"points": [[0, 0], [1, 1]], "degree": 9}), true),
            (json!({"points": [[0, 0], [1, 1]], "degree": 0}), false),
            (json!({"points": [[0, 0], [1, 1]], "degree": 10}), false),
            (json!({"points": [[0, 0], [1, 1]], "degree": 2.5}), false),
            (json!({"points": [[0, 0], [1, 1]], "degree": "6"}), false),
        ],
    );
    takes(
        input_schema_for::<BlendCurveParams>(),
        &[
            (json!({"a": "l1.end", "b": "l2.start", "continuity": "G3"}), true),
            (json!({"a": "l1.end", "b": "l2.start", "continuity": ""}), true),
            (json!({"a": "l1.end"}), false),
        ],
    );
    takes(
        input_schema_for::<CenterlineParams>(),
        &[
            (json!({"curves": "l1"}), true),
            (json!({"curves": ["l1", "l2"], "value": false}), true),
            (json!({"curves": []}), false),
            (json!({}), false),
        ],
    );
    takes(
        input_schema_for::<SketchTextParams>(),
        &[
            (json!({"text": "x", "at": [0, 0]}), true),
            (json!({"text_expression": "'x'", "at": ["w / 2", "5"]}), true),
            (json!({"text": "x", "at": {"x": 1, "y": 2}, "height": "h", "angle": "30 deg", "align": "CENTRE", "path": ""}), true),
            (json!({"text": "x", "at": [0, 0], "vertical_align": "middle"}), true),
            (json!({"text": "x", "at": [0, 0], "vertical_align": " Centre "}), true),
            (json!({"text": "x", "at": [0, 0], "vertical_align": 5}), false),
            (json!({"text": "x"}), false),
            (json!({"at": [0, 0]}), false),
            (json!({"text": "x", "at": [0, 0], "height": 0}), false),
        ],
    );
    takes(
        input_schema_for::<EditTextParams>(),
        &[
            (json!({"link": "j1", "text": "y"}), true),
            (json!({"entity": "n1", "at": [1, 2]}), true),
            (json!({"link": "j1", "vertical_align": "bottom"}), true),
            (json!({"edits": [{"link": "j1"}, {"entity": "n1", "height": 4}], "live": false}), true),
            (json!({"edits": []}), false),
            (json!({"edits": [{"text": "y"}]}), false),
            (json!({"text": "y"}), false),
        ],
    );
}

/// The point forms the types take are the forms the handlers read: `sketch.line.midpoint` snaps
/// its points, `sketch.blend_curve` does not.
#[test]
fn point_forms_match_the_point_readers() {
    let refused =
        |e: &crate::EngineError| e.to_string().contains("a point must be [x, y]") || e.to_string().contains("a point's coordinates must be");
    let forms = [
        json!([1, 2]),
        json!({"x": 1, "y": 2}),
        json!([1e9, 2]),
        json!([1, "2"]),
        json!(["1 mm", "2"]),
        json!(["1", true]),
        json!([true, "2"]),
        json!(["", 2]),
        json!([" ", 2]),
        json!(["x".repeat(4097), 2]),
        json!([1e9, "2"]),
        json!([null, "2"]),
        json!([1, 2, 3]),
        json!([1]),
        json!([]),
        json!("l1.end"),
        json!(""),
        json!("mid:l1"),
        json!("vertex:1,2,3"),
        json!({"ref": "l1.end"}),
        json!({"ref": 5}),
        json!({"ref": 5, "at": [1, 2]}),
        json!({"ref": "l1.end", "at": 5}),
        json!({"at": [1, 2]}),
        json!({"at": {"x": 1, "y": 2}}),
        json!({"at": [1, "2"]}),
        json!({"at": 5}),
        json!({"vertex": [1, 2, 3]}),
        json!({"vertex": [1, 2]}),
        json!({"vertex": [1, 2], "at": [1, 2]}),
        json!({"on_edge": {"x": 1, "y": 2, "z": 3}}),
        json!({"on_edge": "x"}),
        json!({}),
        json!({"x": 1}),
        json!(5),
        json!(true),
        json!(null),
        json!([[1, 2]]),
    ];
    for v in forms {
        let mut s = drawing(ParamCheck::Off);
        let snapped = s.execute("sketch.line.midpoint", &json!({"mid": v, "end": [7, 7]}));
        assert_eq!(crate::cmd::point_arg_form(&v, true).is_ok(), !snapped.as_ref().err().is_some_and(refused), "mid {v}: {snapped:?}");
        let mut s = drawing(ParamCheck::Off);
        let plain = s.execute("sketch.blend_curve", &json!({"a": v, "b": "l2.end"}));
        assert_eq!(crate::cmd::point_arg_form(&v, false).is_ok(), !plain.as_ref().err().is_some_and(refused), "a {v}: {plain:?}");
        // The type says the same.
        assert_eq!(serde_json::from_value::<super::SnapPoint>(v.clone()).is_ok(), crate::cmd::point_arg_form(&v, true).is_ok(), "{v}");
        assert_eq!(serde_json::from_value::<super::SketchPoint>(v.clone()).is_ok(), crate::cmd::point_arg_form(&v, false).is_ok(), "{v}");
    }
}

/// A text edit made `live` goes to the live runner, which the check doesn't wrap yet: it still
/// replies as the output schema says, and says nothing about its keys.
#[test]
fn a_live_text_edit_replies_as_its_schema_says() {
    let mut s = drawing(ParamCheck::Warn);
    let link = text_link();
    let r = run(&mut s, "sketch.edit_text", json!({"link": link, "height": 7, "live": true, "unknown": 1}));
    matches(output_schema_for::<EditTextResult>(), &r);
    assert!(r.get("param_warnings").is_none() && r["link"] == json!(link), "{r}");
}

/// The patterns that spell what a handler reads ignoring case and blanks.
#[test]
fn the_case_blind_patterns_say_what_the_handlers_read() {
    assert_eq!(
        super::word_pattern(&["left", "right"]),
        format!("^[{0}]*([Ll][Ee][Ff][Tt]|[Rr][Ii][Gg][Hh][Tt])[{0}]*$", crate::schema::types::whitespace_class())
    );
}

/// Missing-glyph warnings on `sketch.text` and `sketch.edit_text` (single, batch, and live) match
/// their output schemas when present and are omitted when clean.
#[test]
fn text_replies_with_or_without_warnings_match_their_output_schemas() {
    let mut s = drawing(ParamCheck::Warn);
    let clean = run(&mut s, "sketch.text", json!({"text": "AB", "at": [0, 60]}));
    matches(output_schema_for::<TextResult>(), &clean);
    assert!(clean.get("warnings").is_none(), "{clean}");
    let link_a = clean["link"].as_str().unwrap_or_default().to_string();

    let missing = run(&mut s, "sketch.text", json!({"text": "A \u{2161} B", "at": [0, 80]}));
    matches(output_schema_for::<TextResult>(), &missing);
    assert!(missing["warnings"].as_array().is_some_and(|w| w.len() == 1), "{missing}");
    let link_b = missing["link"].as_str().unwrap_or_default().to_string();

    let edit_missing = run(&mut s, "sketch.edit_text", json!({"link": link_a, "text": "A \u{2161} B"}));
    matches(output_schema_for::<EditTextResult>(), &edit_missing);
    assert!(edit_missing["warnings"].as_array().is_some_and(|w| w.len() == 1), "{edit_missing}");

    let edit_clean = run(&mut s, "sketch.edit_text", json!({"link": link_a, "text": "AB"}));
    matches(output_schema_for::<EditTextResult>(), &edit_clean);
    assert!(edit_clean.get("warnings").is_none(), "{edit_clean}");

    let batch_missing = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": link_a, "text": "A \u{2161} B"}, {"link": link_b, "text": "AB"}]}));
    matches(output_schema_for::<EditTextResult>(), &batch_missing);
    assert!(batch_missing["warnings"].as_array().is_some_and(|w| w.len() == 1), "{batch_missing}");

    let batch_clean = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": link_a, "text": "AB"}, {"link": link_b, "text": "CD"}]}));
    matches(output_schema_for::<EditTextResult>(), &batch_clean);
    assert!(batch_clean.get("warnings").is_none(), "{batch_clean}");

    let live_missing = run(&mut s, "sketch.edit_text", json!({"link": link_a, "text": "A \u{2161} B", "live": true}));
    matches(output_schema_for::<EditTextResult>(), &live_missing);
    assert!(live_missing["warnings"].as_array().is_some_and(|w| w.len() == 1), "{live_missing}");
}

/// A size too large for the handlers is called so in strict too, with the handlers' own words
/// (it said "must be a number").
#[test]
fn strict_names_a_size_that_is_too_large_as_the_handlers_do() {
    let at = json!([0, 0]);
    assert_strict_keeps_todays_errors_in_a_sketch(&[
        ("sketch.circle.center", json!({"center": at, "radius": 1e12})),
        ("sketch.circle.center", json!({"center": at, "diameter": 1e12})),
        ("sketch.polygon.inscribed", json!({"center": at, "radius": 1e12, "sides": 6})),
        ("sketch.polygon.circumscribed", json!({"center": at, "diameter": 1e12, "sides": 6})),
        ("sketch.slot.overall", json!({"p0": at, "p1": [20, 0], "width": 1e12})),
        ("sketch.offset", json!({"curves": ["c1"], "distance": 1e12})),
    ]);
}
