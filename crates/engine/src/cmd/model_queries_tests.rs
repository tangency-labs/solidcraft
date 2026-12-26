//! Exact tests for `model.face_outlines` (#17901): box outlines, paging, reply byte budget,
//! circular holes, fillet arcs, placed component coordinates, refusals and schema conformance.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, TAU};

use serde_json::{Value, json};

use super::{MAX_REPLY_BYTES, face_outlines, face_outlines_with_budget};
use crate::Session;
use crate::schema::model_queries::{FaceOutlines, FaceOutlinesParams};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

#[test]
fn face_outlines_schemas_and_keys_agree() {
    assert_keys(input_schema_for::<FaceOutlinesParams>(), &["body", "faces", "limit", "offset"]);
}

#[test]
fn face_outlines_box_paging_schema_and_read_only() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    let undo = s.undo.len();
    let before = serde_json::to_value(&s.doc).unwrap();

    let output_schema = output_schema_for::<FaceOutlines>();
    let schema_val = output_schema.as_value();

    let all = run(&mut s, "model.face_outlines", json!({"body": "Part"}));
    assert!(conforms(schema_val, schema_val, &all), "{all}");
    assert!(all.get("param_warnings").is_none(), "{all}");
    let faces = all["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 6);
    assert!(all["next"].is_null());

    // Warn mode on a misspelt key still replies with a schema-conforming object carrying warnings.
    let warned = run(&mut s, "model.face_outlines", json!({"body": "Part", "extra": true}));
    assert!(conforms(schema_val, schema_val, &warned), "{warned}");
    assert!(warned.get("param_warnings").is_some(), "{warned}");

    let top = faces.iter().find(|f| f["plane"]["normal"][2].as_f64().unwrap() > 0.99).unwrap();
    assert_eq!(top["plane"]["normal"], json!([0.0, 0.0, 1.0]));
    let outer = top["loops"][0]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 4);
    assert!(top["loops"][0]["holes"].as_array().unwrap().is_empty());

    let mut corners = Vec::new();
    for seg in outer {
        assert_eq!(seg["type"], "line");
        for key in ["a", "b"] {
            let p = seg[key].as_array().unwrap();
            assert!((p[2].as_f64().unwrap() - 10.0).abs() < 1e-9);
            corners.push((p[0].as_f64().unwrap().round() as i32, p[1].as_f64().unwrap().round() as i32));
        }
    }
    corners.sort();
    corners.dedup();
    assert_eq!(corners, [(0, 0), (0, 30), (40, 0), (40, 30)]);

    // Paging one face at a time visits the exact same faces in the exact same order.
    let mut offset = 0;
    let mut seen = Vec::new();
    loop {
        let page = run(&mut s, "model.face_outlines", json!({"body": "Part", "limit": 1, "offset": offset}));
        assert!(conforms(schema_val, schema_val, &page), "{page}");
        assert!(page.get("param_warnings").is_none(), "{page}");
        assert_eq!(page["faces"].as_array().unwrap().len(), 1);
        seen.push(page["faces"][0]["index"].as_u64().unwrap());
        let Some(next) = page["next"].as_u64() else { break };
        assert_eq!(next, offset + 1);
        offset = next;
    }
    assert_eq!(seen, faces.iter().map(|f| f["index"].as_u64().unwrap()).collect::<Vec<_>>());

    // Selecting one face by index matches the full-body entry exactly.
    let selected = run(&mut s, "model.face_outlines", json!({"body": "Part", "faces": [{"index": top["index"]}]}));
    assert!(conforms(schema_val, schema_val, &selected), "{selected}");
    assert_eq!(selected["faces"][0], *top);

    // Empty selection and offset at end return an empty page with next = null.
    for params in [json!({"body": "Part", "faces": []}), json!({"body": "Part", "offset": faces.len()})] {
        let page = run(&mut s, "model.face_outlines", params);
        assert!(conforms(schema_val, schema_val, &page), "{page}");
        assert_eq!(page["body"], "Part");
        assert_eq!(page["faces"], json!([]));
        assert!(page["next"].is_null());
    }

    // Command metadata: read-only effect and published input/output schemas.
    let spec = crate::command_specs().into_iter().find(|c| c.id == "model.face_outlines").unwrap();
    assert_eq!(spec.effect, craft_plugin::Effect::Read);
    let described = run(&mut s, "engine.describe", json!({"command": "model.face_outlines"}));
    assert!(described["input"].is_object() && described["output"].is_object());

    // Design and undo history are untouched.
    assert_eq!(s.undo.len(), undo);
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
}

#[test]
fn face_outlines_hole_circle_and_fillet_arc() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 10, "body": "Part"}));

    let page = run(&mut s, "model.face_outlines", json!({"body": "Part"}));
    let top = page["faces"].as_array().unwrap().iter().find(|f| f["plane"]["normal"][2].as_f64().unwrap() > 0.99).unwrap();
    let holes = top["loops"][0]["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0].as_array().unwrap().len(), 1);
    let circle = &holes[0][0];
    assert_eq!(circle["type"], "circle");
    assert!((circle["radius"].as_f64().unwrap() - 5.0).abs() < 1e-9);
    // Hole is clockwise when viewed against +Z, so sweep_rad = -TAU about [0, 0, 1].
    assert!((circle["sweep_rad"].as_f64().unwrap() + TAU).abs() < 1e-9, "{circle}");
    assert_eq!(circle["axis"], json!([0.0, 0.0, 1.0]));
    for (got, want) in circle["center"].as_array().unwrap().iter().zip([20.0, 15.0, 10.0]) {
        assert!((got.as_f64().unwrap() - want).abs() < 1e-8);
    }

    // Round one vertical edge (radius 3) -> top face outer loop gains a 90° CCW arc of radius 3.
    run(&mut s, "solid.fillet", json!({"body": "Part", "edges": [[0, 0, 5]], "radius": 3}));
    let page = run(&mut s, "model.face_outlines", json!({"body": "Part"}));
    let top = page["faces"].as_array().unwrap().iter().find(|f| f["plane"]["normal"][2].as_f64().unwrap() > 0.99).unwrap();
    let arc = top["loops"][0]["outer"].as_array().unwrap().iter().find(|e| e["type"] == "arc").unwrap();
    assert!((arc["radius"].as_f64().unwrap() - 3.0).abs() < 1e-8);
    assert!((arc["sweep_rad"].as_f64().unwrap() - FRAC_PI_2).abs() < 1e-8, "{arc}");
    assert_eq!(arc["axis"], json!([0.0, 0.0, 1.0]));
    for (got, want) in arc["center"].as_array().unwrap().iter().zip([3.0, 3.0, 10.0]) {
        assert!((got.as_f64().unwrap() - want).abs() < 1e-8);
    }
}

#[test]
fn face_outlines_byte_budget_pages_without_skipping_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    let params = json!({"body": "Part"});
    let all = face_outlines(&mut s, &params).unwrap();
    let first = face_outlines(&mut s, &json!({"body": "Part", "limit": 1})).unwrap();
    let budget = serde_json::to_vec(&first).unwrap().len();
    let page = face_outlines_with_budget(&mut s, &params, budget).unwrap();
    assert_eq!(page, first);
    let rest = face_outlines_with_budget(&mut s, &json!({"body": "Part", "offset": page["next"]}), MAX_REPLY_BYTES).unwrap();
    let mut faces = page["faces"].as_array().unwrap().clone();
    faces.extend(rest["faces"].as_array().unwrap().iter().cloned());
    assert_eq!(faces, *all["faces"].as_array().unwrap());
    assert!(rest["next"].is_null());

    let final_budget = serde_json::to_vec(&all).unwrap().len() - 1;
    let page = face_outlines_with_budget(&mut s, &params, final_budget).unwrap();
    assert_eq!(page["faces"].as_array().unwrap().len(), 5);
    assert_eq!(page["next"], 5);

    let err = face_outlines_with_budget(&mut s, &params, budget - 1).unwrap_err();
    assert!(err.to_string().contains("one face exceeds"), "{err}");

    // In Warn mode, room for `param_warnings` is reserved so the final reply stays within budget.
    s.param_check = ParamCheck::Warn;
    let warned_params = json!({"body": "Part", "extra": true});
    let warned_final = run(&mut s, "model.face_outlines", warned_params.clone());
    let warned_len = serde_json::to_vec(&warned_final).unwrap().len();
    let base_with_warn_reserve = face_outlines_with_budget(&mut s, &warned_params, warned_len - 1).unwrap();
    assert_eq!(base_with_warn_reserve["faces"].as_array().unwrap().len(), 5);
    assert_eq!(base_with_warn_reserve["next"], 5);
}

#[test]
fn face_outlines_uses_placed_model_coordinates() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "Fixture", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "translate": [100, 200, 300]}));

    let page = run(&mut s, "model.face_outlines", json!({"body": "Part"}));
    let top = page["faces"].as_array().unwrap().iter().find(|f| f["plane"]["normal"][2].as_f64().unwrap() > 0.99).unwrap();
    for line in top["loops"][0]["outer"].as_array().unwrap() {
        for key in ["a", "b"] {
            assert!((line[key][2].as_f64().unwrap() - 310.0).abs() < 1e-8);
            assert!((100.0 - 1e-8..=140.0 + 1e-8).contains(&line[key][0].as_f64().unwrap()));
            assert!((200.0 - 1e-8..=230.0 + 1e-8).contains(&line[key][1].as_f64().unwrap()));
        }
    }
}

#[test]
fn face_outlines_refuses_invalid_inputs_curved_faces_splines_and_meshes() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    for p in [
        json!({}),
        json!({"body": ""}),
        json!({"body": "missing"}),
        json!({"body": "Part", "limit": 0}),
        json!({"body": "Part", "limit": 65}),
        json!({"body": "Part", "offset": 7}),
        json!({"body": "Part", "faces": [{"index": 999}]}),
        json!({"body": "Part", "faces": [{"index": -1}]}),
        json!({"body": "Part", "faces": vec![json!({"index": 0}); 257]}),
        json!({"body": "Part", "extra": true}),
    ] {
        assert!(s.execute("model.face_outlines", &p).is_err(), "{p}");
    }

    // Curved cylindrical face is refused when explicitly requested; omitting `faces` reads only the 2 planar caps.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Cylinder", "operation": "new"}));
    let all_caps = run(&mut s, "model.face_outlines", json!({"body": "Cylinder"}));
    assert_eq!(all_caps["faces"].as_array().unwrap().len(), 2);
    let top_cap = all_caps["faces"].as_array().unwrap().iter().find(|f| f["plane"]["normal"][2].as_f64().unwrap() > 0.99).unwrap();
    let outer = top_cap["loops"][0]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 1);
    assert_eq!(outer[0]["type"], "circle");
    assert!((outer[0]["sweep_rad"].as_f64().unwrap() - TAU).abs() < 1e-9);

    let faces = run(&mut s, "model.faces", json!({"body": "Cylinder"}));
    let curved = faces["faces"].as_array().unwrap().iter().find(|f| f["cylinder"].is_object()).unwrap();
    assert!(s.execute("model.face_outlines", &json!({"body": "Cylinder", "faces": [{"index": curved["index"]}]})).is_err());

    // Planar faces bounded by a free-form spline are listed in `refused` when reading all planar
    // faces (never flattened to a polyline) and return an error when explicitly requested,
    // including a nearly-straight spline within tolerance of its chord.
    let output_schema = output_schema_for::<FaceOutlines>();
    let schema_val = output_schema.as_value();

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SplineSketch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0], [10, -5]], "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "body_name": "Blob"}));
    let blob_all = run(&mut s, "model.face_outlines", json!({"body": "Blob"}));
    assert!(conforms(schema_val, schema_val, &blob_all), "{blob_all}");
    assert!(blob_all["faces"].as_array().unwrap().is_empty(), "{blob_all}");
    let blob_refused = blob_all["refused"].as_array().unwrap();
    assert_eq!(blob_refused.len(), 2, "{blob_all}");
    for r in blob_refused {
        assert!(r["reason"].as_str().unwrap().contains("free-form"), "{r}");
    }
    let spline_err =
        s.execute("model.face_outlines", &json!({"body": "Blob", "faces": [{"index": blob_refused[0]["index"]}]})).unwrap_err().to_string();
    assert!(spline_err.contains("free-form"), "{spline_err}");

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NearFlatSpline"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [5, 1e-6], [10, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 10]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [0, 10]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "body_name": "NearFlat"}));
    let near_flat_all = run(&mut s, "model.face_outlines", json!({"body": "NearFlat"}));
    assert!(conforms(schema_val, schema_val, &near_flat_all), "{near_flat_all}");
    let near_flat_faces = near_flat_all["faces"].as_array().unwrap();
    assert_eq!(near_flat_faces.len(), 1, "{near_flat_all}");
    assert_eq!(near_flat_faces[0]["loops"][0]["outer"].as_array().unwrap().len(), 4);
    let near_flat_refused = near_flat_all["refused"].as_array().unwrap();
    assert_eq!(near_flat_refused.len(), 4, "{near_flat_all}");
    for r in near_flat_refused {
        assert!(r["reason"].as_str().unwrap().contains("free-form"), "{r}");
    }
    let near_flat_err =
        s.execute("model.face_outlines", &json!({"body": "NearFlat", "faces": [{"index": near_flat_refused[0]["index"]}]})).unwrap_err().to_string();
    assert!(near_flat_err.contains("free-form"), "{near_flat_err}");

    // Mesh bodies are refused.
    let mut mesh_session = crate::tests::mesh_convert::imported_box();
    let mesh_err = mesh_session.execute("model.face_outlines", &json!({"body": "Mesh"})).unwrap_err().to_string();
    assert!(mesh_err.contains("mesh bodies are not supported"), "{mesh_err}");
}

#[test]
fn face_outlines_lists_refused_elliptical_face_and_returns_other_faces() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Slanted", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "SlantCut"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 10], [10, 18], [10, 25], [-10, 25]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "SlantCut", "distance": 20, "direction": "symmetric", "operation": "cut", "targets": ["Slanted"]}));

    let output_schema = output_schema_for::<FaceOutlines>();
    let schema_val = output_schema.as_value();

    let all = run(&mut s, "model.face_outlines", json!({"body": "Slanted"}));
    assert!(conforms(schema_val, schema_val, &all), "{all}");
    assert!(all["next"].is_null(), "{all}");
    let faces = all["faces"].as_array().unwrap();
    let refused = all.get("refused").and_then(Value::as_array).unwrap_or_else(|| panic!("expected refused face in {all}"));
    assert_eq!(faces.len(), 1, "{all}");
    assert_eq!(refused.len(), 1, "{all}");

    // The circular bottom cap is returned normally.
    assert!((faces[0]["plane"]["normal"][2].as_f64().unwrap() + 1.0).abs() < 1e-9, "{all}");
    let outer = faces[0]["loops"][0]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 1);
    assert_eq!(outer[0]["type"], "circle");
    assert!((outer[0]["radius"].as_f64().unwrap() - 5.0).abs() < 1e-9);
    assert!((outer[0]["sweep_rad"].as_f64().unwrap() - TAU).abs() < 1e-9);

    // The slanted elliptical cap is listed in `refused` with its reason, and fails when explicitly requested.
    let slanted_index = refused[0]["index"].as_u64().unwrap();
    assert!(refused[0]["reason"].as_str().unwrap().contains("free-form"), "{all}");
    let explicit_err = s.execute("model.face_outlines", &json!({"body": "Slanted", "faces": [{"index": slanted_index}]})).unwrap_err().to_string();
    assert!(explicit_err.contains("free-form"), "{explicit_err}");

    // Paging visits both the returned face and the refused face in order.
    let mut offset = 0u64;
    let mut paged_faces = Vec::new();
    let mut paged_refused = Vec::new();
    loop {
        let page = run(&mut s, "model.face_outlines", json!({"body": "Slanted", "limit": 1, "offset": offset}));
        assert!(conforms(schema_val, schema_val, &page), "{page}");
        for f in page["faces"].as_array().unwrap() {
            paged_faces.push(f["index"].as_u64().unwrap());
        }
        if let Some(items) = page.get("refused").and_then(Value::as_array) {
            for r in items {
                paged_refused.push(r["index"].as_u64().unwrap());
            }
        }
        let Some(next) = page["next"].as_u64() else { break };
        assert_eq!(next, offset + 1);
        offset = next;
    }
    assert_eq!(paged_faces, vec![faces[0]["index"].as_u64().unwrap()]);
    assert_eq!(paged_refused, vec![slanted_index]);
}
