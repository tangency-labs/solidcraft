//! Joint origins found by their face's name: a part jointed to a hole stays on it, on the same
//! side and turned the same way, as the design's parameters change.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::joints::{Snap, XRef};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{occ, place, run};
use crate::Session;

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

#[test]
fn secondary_construction_axis_tracks_two_associative_hole_centres() {
    use solidcraft_doc::{Document, apply_vector};
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "DX", "expression": "8 mm"}));
    run(&mut s, "parameters.change", json!({"name": "DY", "expression": "6 mm"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 4}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 4], "diameter": 2}));
    run(&mut s, "solid.hole", json!({"position": ["5 mm + DX", "5 mm + DY", 4], "diameter": 2}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [6, 5, 4]}, "name": "First"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [14, 11, 4]}, "name": "Second"}));
    let id = run(
        &mut s,
        "construct.axis.two_points",
        json!({
            "a": {"construct_point": "First"}, "b": {"construct_point": "Second"}, "name": "Between",
        }),
    )["feature"]
        .as_u64()
        .unwrap();
    let x = json!({"reference": {"type": "construction", "feature": id}});
    run(&mut s, "joint.origin", json!({"occurrence": 0, "circle": [5, 5, 4], "z": [0, 0, 1], "x": x, "name": "OnHole"}));
    let check = |s: &Session, expected: Vec3| {
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == "OnHole").unwrap().origin;
        assert!(matches!(o.snap, Snap::CircleCenter { x: Some(XRef::Reference { .. }), .. }));
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        assert!(near(apply_vector(&m, Vec3::X), expected));
        assert!(near(solidcraft_doc::apply_point(&m, Vec3::ZERO), Vec3::new(5.0, 5.0, 4.0)));
    };
    check(&s, Vec3::new(0.8, 0.6, 0.0));
    run(&mut s, "parameters.change", json!({"name": "DX", "expression": "6 mm"}));
    run(&mut s, "parameters.change", json!({"name": "DY", "expression": "8 mm"}));
    check(&s, Vec3::new(0.6, 0.8, 0.0));
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    check(&reopened, Vec3::new(0.6, 0.8, 0.0));
    let before = reopened.doc.clone();
    for z in [json!([0, 0, 1]), Value::Null] {
        assert!(
            reopened
                .execute(
                    "joint.origin",
                    &json!({"occurrence": 0, "circle": [5, 5, 4], "z": z,
            "x": {"reference": {"type": "construction", "feature": 999999}}, "name": "Bad"})
                )
                .is_err()
        );
        assert_eq!(reopened.doc, before);
    }
}

#[test]
fn secondary_construction_axis_follows_centres_when_the_other_cylinder_tilts() {
    use solidcraft_doc::{Document, apply_vector};
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 1, "height": 2, "operation": "new", "body_name": "First"}));
    let other = run(
        &mut s,
        "solid.cylinder",
        json!({"base": [8, 6, 4], "axis": [1, 0, 0], "radius": 1, "height": 2,
        "operation": "new", "body_name": "Other"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "construct.point.center", json!({"of": {"edge": [1, 0, 2]}, "name": "FirstCenter"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [8, 7, 4]}, "name": "OtherCenter"}));
    let axis = run(
        &mut s,
        "construct.axis.two_points",
        json!({"a": {"construct_point": "FirstCenter"},
        "b": {"construct_point": "OtherCenter"}, "name": "Between"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "joint.origin",
        json!({"occurrence": 0, "circle": [0, 0, 2], "z": [0, 0, 1],
        "x": {"reference": {"type": "construction", "feature": axis}}, "name": "Clocked"}),
    );
    let check = |s: &Session| {
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == "Clocked").unwrap().origin;
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        assert!(near(apply_vector(&m, Vec3::X), Vec3::new(0.8, 0.6, 0.0)));
        assert!(near(apply_vector(&m, Vec3::Z), Vec3::Z));
        assert!(near(solidcraft_doc::apply_point(&m, Vec3::ZERO), Vec3::new(0.0, 0.0, 2.0)));
    };
    check(&s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": other, "command": "solid.cylinder",
        "params": {"base": [8, 6, 4], "axis": [0, 1, 0], "radius": 1, "height": 2, "operation": "new", "body_name": "Other"}}),
    );
    check(&s);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    check(&reopened);
}

#[test]
fn joint_origin_names_in_face_or_circle_explain_the_correct_form() {
    let mut s = Session::default();
    for (name, corner) in [("A", [0, 0, 0]), ("B", [40, 0, 0])] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": corner}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    run(&mut s, "joint.origin", json!({"name": "TopA", "occurrence": "A:1", "face": [10, 10, 10]}));
    run(&mut s, "joint.origin", json!({"name": "BotB", "occurrence": "B:1", "face": [50, 10, 0]}));
    for field in ["face", "circle"] {
        for (side, name, occurrence) in [("a", "TopA", "A:1"), ("b", "BotB", "B:1")] {
            let mut params = json!({"type": "rigid", "a": "TopA", "b": "BotB"});
            params[side] = json!({"occurrence": occurrence, field: name});
            let error = s.execute("joint.create", &params).unwrap_err().to_string();
            assert_eq!(
                error,
                format!("invalid parameters for `joint.create`: `{name}` is a joint origin: pass it as the whole origin, not as a `{field}` name")
            );
            assert!(s.doc.assembly.joints.is_empty());
        }
    }
    let error = s.execute("joint.create", &json!({"type": "rigid", "a": {"face": "Missing"}, "b": "BotB"})).unwrap_err().to_string();
    assert!(error.contains("no face is named `Missing`"), "{error}");
    let result = run(&mut s, "joint.create", json!({"type": "rigid", "a": "TopA", "b": "BotB"}));
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(0), "{result}");
    assert_eq!(s.doc.assembly.joints.len(), 1);
}

/// Widths swept: small steps (a hole's wall in a 1 mm plate is a few long facets, and a pick
/// stored at the old width lies beside the moved hole) and large ones.
const WIDTHS: [f64; 9] = [302.0, 304.0, 310.0, 330.0, 400.0, 450.0, 510.0, 301.0, 300.0];

#[test]
fn secondary_alignment_circle_centers_clock_parallel_hole_origins_and_recompute() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"guideY","expression":"20 mm"}));
    for (name, corner, first_hole, guide_hole) in [("A", 0, 20, 80), ("B", 150, 170, 230)] {
        run(&mut s, "component.activate", json!({"component":"root"}));
        run(&mut s, "component.create", json!({"name":name}));
        run(&mut s, "solid.box", json!({"length":100,"width":80,"height":10,"corner":[corner,0,0]}));
        run(&mut s, "solid.hole", json!({"position":[first_hole,20,10],"diameter":6}));
        run(&mut s, "solid.hole", json!({"position":[guide_hole,"guideY",10],"diameter":6}));
    }
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":"A:1","grounded":true}));
    let names = |s: &Session, component: &str, wall_pick: Vec3, end_pick: Vec3| {
        let c = s.doc.find_component(component).unwrap();
        let st = s.model.state();
        let wall = solidcraft_doc::joints::face_name_at(&s.doc, &st, c, wall_pick, true).unwrap();
        let end = solidcraft_doc::joints::face_name_at(&s.doc, &st, c, end_pick, false).unwrap();
        json!({"reference":{"type":"circle_center","name":wall,"end":end}})
    };
    let (a, b) = (
        names(&s, "A", Vec3::new(83.0, 20.0, 5.0), Vec3::new(50.0, 40.0, 10.0)),
        names(&s, "B", Vec3::new(233.0, 20.0, 5.0), Vec3::new(200.0, 40.0, 10.0)),
    );
    let p = json!({"name":"Clocked","type":"rigid","a":{"occurrence":"A","circle":[23,20,9]},"b":{"occurrence":"B","circle":[173,20,9]},"a_alignment":a,"b_alignment":b});
    run(&mut s, "joint.create", p);
    run(&mut s, "parameters.change", json!({"name":"guideY","expression":"40 mm"}));
    let joint = &s.doc.assembly.joints[0];
    let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &joint.a).unwrap();
    let x = Vec3::new(frame[0][0], frame[0][1], frame[0][2]);
    // The independent direction of the 60-by-20 fixture is (3/sqrt(10), 1/sqrt(10), 0).
    assert!(near(x, Vec3::new(0.9486832980505138, 0.31622776601683794, 0.0)));
    let reopened: solidcraft_doc::Document = serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap();
    assert_eq!(reopened.assembly.joints, s.doc.assembly.joints);
    let before = s.doc.clone();
    let wrong = s.execute("joint.edit", &json!({"joint":"Clocked","b_alignment":a})).unwrap_err().to_string();
    assert!(wrong.contains("origin's component"), "{wrong}");
    assert_eq!(s.doc, before);
    let mut missing = b.clone();
    missing["reference"]["end"] = json!("missing-end");
    assert!(s.execute("joint.edit", &json!({"joint":"Clocked","b_alignment":missing})).is_err());
    let c = s.doc.find_component("A").unwrap();
    let first = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), c, Vec3::new(23.0, 20.0, 5.0), true).unwrap();
    let mut coincident = a.clone();
    coincident["reference"]["name"] = json!(first);
    let error = s.execute("joint.edit", &json!({"joint":"Clocked","a_alignment":coincident})).unwrap_err().to_string();
    assert!(error.contains("primary axis"), "{error}");
    assert_eq!(s.doc, before);
    // Explicit Axis mode remains directional, so parallel hole axes are still refused.
    assert!(
        s.execute("joint.edit", &json!({"joint":"Clocked","a_alignment":{"reference":{"type":"cylinder","name":a["reference"]["name"]}}}))
            .unwrap_err()
            .to_string()
            .contains("parallel")
    );
}

#[test]
fn secondary_alignment_hole_axis_keeps_identity_but_rejects_ambiguous_seam_and_wrong_owner() {
    let (mut s, _, _, mut p) = alignment_boxes();
    run(&mut s, "component.activate", json!({"component":"A"}));
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"diameter":6}));
    let st = s.model.state();
    let body = st.body("Body1").unwrap();
    let names = solidcraft_doc::naming::edge_names(body);
    // Current exact topology has no unverified seam in this fixture. A saved tie-break
    // token is nevertheless an ambiguous identity and must never be guessed on reload.
    let seam = format!("{}~1", names.iter().find(|name| !name.is_empty() && !name.contains('~')).unwrap());
    p["a_alignment"] = json!({"reference":{"type":"edge","name":seam}});
    assert!(s.execute("joint.create", &p).unwrap_err().to_string().contains("ambiguous"));
    let component = s.doc.find_component("A").unwrap();
    let wall = solidcraft_doc::joints::face_name_at(&s.doc, &st, component, Vec3::new(13.0, 10.0, 5.0), true).unwrap();
    // Use X-facing primaries so the hole's Z axis supplies a valid secondary direction.
    p["a"]["face"] = json!([20, 10, 5]);
    p["b"]["face"] = json!([30, 10, 5]);
    p["a_alignment"] = json!({"reference":{"type":"cylinder","name":wall}});
    p.as_object_mut().unwrap().remove("b_alignment");
    run(&mut s, "joint.create", p);
    let before = s.doc.clone();
    let error =
        s.execute("joint.edit", &json!({"joint":"Aligned","b_alignment":{"reference":{"type":"cylinder","name":wall}}})).unwrap_err().to_string();
    assert!(error.contains("origin's component"), "{error}");
    assert_eq!(s.doc, before);
}

fn alignment_boxes() -> (Session, String, String, Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "jointTurn", "expression": "17 deg"}));
    for (name, x) in [("A", 0), ("B", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "A:1", "grounded": true}));
    let name = |c, p| solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), s.doc.find_component(c).unwrap(), p, false).unwrap();
    let a = name("A", Vec3::new(20.0, 10.0, 5.0));
    let b = name("B", Vec3::new(40.0, 20.0, 5.0));
    let p = json!({"type": "rigid", "name": "Aligned", "angle": "jointTurn",
        "a": {"occurrence": "A", "face": [10, 10, 10]}, "b": {"occurrence": "B", "face": [40, 10, 0]},
        "a_alignment": {"face": a}, "b_alignment": {"face": b}});
    (s, a, b, p)
}

#[test]
fn coderabbit_review_primary_replacement_preserves_planar_alignment() {
    for (side, occurrence, parallel_pick) in [("a", "A", Vec3::new(20.0, 10.0, 5.0)), ("b", "B", Vec3::new(40.0, 20.0, 5.0))] {
        let (mut s, _, _, p) = alignment_boxes();
        let component = s.doc.find_component(occurrence).unwrap();
        let parallel = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), component, parallel_pick, false).unwrap();
        run(&mut s, "joint.create", p);
        let before = s.doc.assembly.joints[0].clone();
        let old = if side == "a" { &before.a.snap } else { &before.b.snap };
        let Snap::FaceCenter { face: Some(primary), x: old_x, .. } = old else { panic!("saved planar-aligned face") };
        run(&mut s, "joint.edit", json!({"joint":"Aligned", side:{"occurrence":occurrence, "face":primary}}));
        let current = &s.doc.assembly.joints[0];
        let Snap::FaceCenter { x, .. } = (if side == "a" { &current.a.snap } else { &current.b.snap }) else {
            panic!("restored planar-aligned face")
        };
        assert_eq!(x, old_x);
        let before = s.doc.clone();
        assert!(s.execute("joint.edit", &json!({"joint":"Aligned", side:{"occurrence":occurrence,"face":parallel}})).is_err());
        assert_eq!(s.doc, before);
    }
}

#[test]
fn secondary_alignment_refuses_duplicate_incident_faces_on_a_single_rim_cap() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10}));
    let cap = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), 0, Vec3::new(0.0, 0.0, 10.0), false).unwrap();
    // The cap has only one boundary edge: repeating it must not identify the cap/wall rim.
    let invalid = format!("{cap}|{cap}");
    let before = s.doc.clone();
    let error = s
        .execute(
            "joint.origin",
            &json!({"name":"Bad", "occurrence":0, "plane":"YZ",
        "x":{"reference":{"type":"edge","name":invalid}}}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("ambiguous"), "{error}");
    assert_eq!(s.doc, before);
}

#[test]
fn secondary_alignment_inspection_reports_secondary_topology() {
    let (mut s, a, _, p) = alignment_boxes();
    run(&mut s, "joint.create", p);
    let r = run(&mut s, "joint.inspect", json!({"joint":"Aligned"}));
    let refs = r["joints"][0]["a"]["references"].as_array().unwrap();
    assert_eq!(refs.iter().filter(|r| r["role"] == "x").count(), 1);
    assert!(refs.iter().any(|r| r["role"] == "x" && r.to_string().contains(&a)));
}

#[test]
fn secondary_alignment_refuses_nested_primary_paths_before_resolving_geometry() {
    let (s, _, _, _) = alignment_boxes();
    let mut origin = solidcraft_doc::joints::JointOrigin::new(
        0,
        Snap::Plane { plane: Box::new(solidcraft_doc::PlaneRef::Origin { name: "XY".into() }), pick: None, x: None },
    );
    origin.inside = vec![999];
    let error =
        super::alignment_param(&s, origin, Some(&json!({"reference":{"type":"origin_axis","axis":"X"}})), "joint.create").unwrap_err().to_string();
    assert!(error.contains("nested occurrence paths"), "{error}");
}

#[test]
fn secondary_alignment_feedback_named_edges_save_reopen_and_reject_missing_identity() {
    let (mut s, _, _, mut p) = alignment_boxes();
    let state = s.model.state();
    let component = s.doc.find_component("A").unwrap();
    let mut faces = [
        solidcraft_doc::joints::face_name_at(&s.doc, &state, component, Vec3::new(10.0, 10.0, 0.0), false).unwrap(),
        solidcraft_doc::joints::face_name_at(&s.doc, &state, component, Vec3::new(10.0, 0.0, 5.0), false).unwrap(),
    ];
    faces.sort();
    let name = faces.join("|");
    p["a_alignment"] = json!({"reference":{"type":"edge","name":name},"reverse":true});
    run(&mut s, "joint.create", p);
    let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &s.doc.assembly.joints[0].a).unwrap();
    let x = Vec3::new(frame[0][0], frame[0][1], frame[0][2]);
    assert!(near(x, Vec3::X) || near(x, -Vec3::X));
    let path = std::env::temp_dir().join(format!("solidcraft-directional-alignment-{}.solidcraft", std::process::id()));
    run(&mut s, "file.save", json!({"path":path}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path":path}));
    let old = s.doc.assembly.joints[0].clone();
    assert!(matches!(&old.a.snap, Snap::FaceCenter { x: Some(XRef::Reference { reverse: true, .. }), .. }));
    assert!(s.execute("joint.edit", &json!({"joint":"Aligned","a_alignment":{"reference":{"type":"edge","name":"missing"}}})).is_err());
    assert_eq!(s.doc.assembly.joints[0], old);
    run(&mut s, "joint.edit", json!({"joint":"Aligned","a_alignment":null}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.joints[0], old);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn secondary_alignment_feedback_construction_and_component_axes_keep_author_identity() {
    let (mut s, _, _, mut p) = alignment_boxes();
    run(&mut s, "component.activate", json!({"component":"A"}));
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[20,0,0]},"name":"GuideAxis"}));
    let axis = s.doc.features.iter().find(|f| f.name == "GuideAxis").unwrap().id;
    run(&mut s, "construct.plane.three_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,10,0]},"c":{"point":[0,0,10]},"name":"GuidePlane"}));
    let plane = s.doc.features.iter().find(|f| f.name == "GuidePlane").unwrap().id;
    run(&mut s, "component.activate", json!({"component":"root"}));
    p["a_alignment"] = json!({"reference":{"type":"construction","feature":axis}});
    run(&mut s, "joint.create", p);
    for reference in
        [json!({"type":"construction_plane","feature":plane}), json!({"type":"origin_axis","axis":"X"}), json!({"type":"origin_plane","plane":"YZ"})]
    {
        run(&mut s, "joint.edit", json!({"joint":"Aligned","a_alignment":{"reference":reference}}));
        let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &s.doc.assembly.joints[0].a).unwrap();
        assert!(near(Vec3::new(frame[0][0], frame[0][1], frame[0][2]), Vec3::X));
    }
    let old = s.doc.assembly.joints[0].clone();
    for reference in [json!({"type":"construction","feature":99999}), json!({"type":"origin_axis","axis":"Z"})] {
        assert!(s.execute("joint.edit", &json!({"joint":"Aligned","a_alignment":{"reference":reference}})).is_err());
        assert_eq!(s.doc.assembly.joints[0], old);
    }
    assert!(s.execute("joint.edit", &json!({"joint":"Aligned","b_alignment":{"reference":{"type":"construction","feature":axis}}})).is_err());
    assert_eq!(s.doc.assembly.joints[0], old);
}

#[test]
fn secondary_alignment_feedback_sketch_line_is_saved_by_sketch_and_curve_identity() {
    let (mut s, _, _, mut p) = alignment_boxes();
    run(&mut s, "component.activate", json!({"component":"A"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"AlignmentSketch"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0]]}));
    let curve = s.model.state().sketch(sketch).unwrap().sketch.curves[0].id.clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    p["a_alignment"] = json!({"reference":{"type":"sketch_line","sketch":sketch,"curve":curve}});
    run(&mut s, "joint.create", p);
    let old = s.doc.assembly.joints[0].clone();
    let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &old.a).unwrap();
    assert!(near(Vec3::new(frame[0][0], frame[0][1], frame[0][2]), Vec3::X));
    assert!(
        s.execute("joint.edit", &json!({"joint":"Aligned","a_alignment":{"reference":{"type":"sketch_line","sketch":sketch,"curve":"gone"}}}))
            .is_err()
    );
    assert_eq!(s.doc.assembly.joints[0], old);
}

#[test]
fn secondary_alignment_feedback_cylinder_and_circular_edge_follow_geometry_changes() {
    let (mut s, _, _, mut p) = alignment_boxes();
    run(&mut s, "component.activate", json!({"component":"A"}));
    run(&mut s, "parameters.change", json!({"name":"guideRadius","expression":"5 mm"}));
    run(&mut s, "solid.cylinder", json!({"base":[70,0,0],"axis":[1,0,0],"radius":"guideRadius","height":20,"body_name":"Guide"}));
    let component = s.doc.find_component("A").unwrap();
    let face = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), component, Vec3::new(80.0, 5.0, 0.0), true).unwrap();
    p["a_alignment"] = json!({"reference":{"type":"cylinder","name":face}});
    run(&mut s, "joint.create", p);
    run(&mut s, "parameters.change", json!({"name":"guideRadius","expression":"7 mm"}));
    let state = s.model.state();
    let cap = solidcraft_doc::joints::face_name_at(&s.doc, &state, component, Vec3::new(70.0, 0.0, 0.0), false).unwrap();
    let mut faces = [face, cap];
    faces.sort();
    let edge = faces.join("|");
    run(&mut s, "joint.edit", json!({"joint":"Aligned","a_alignment":{"reference":{"type":"edge","name":edge}}}));
    run(&mut s, "parameters.change", json!({"name":"guideRadius","expression":"9 mm"}));
    let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &s.doc.assembly.joints[0].a).unwrap();
    let x = Vec3::new(frame[0][0], frame[0][1], frame[0][2]);
    assert!(near(x, Vec3::X) || near(x, -Vec3::X));
    assert!(near(place(&s, "B", Vec3::new(40.0, 10.0, 0.0)), Vec3::new(10.0, 10.0, 10.0)));
}

#[test]
fn secondary_alignment_inverts_each_frame_without_changing_angle_or_anchor() {
    let (mut s, a, b, p) = alignment_boxes();
    run(&mut s, "joint.create", p);
    let old = s.doc.assembly.joints[0].clone();
    for ra in [false, true] {
        for rb in [false, true] {
            for flip in [false, true] {
                run(
                    &mut s,
                    "joint.edit",
                    json!({"joint": "Aligned", "flip": flip,
                    "a_alignment": {"face": a, "reverse": ra}, "b_alignment": {"face": b, "reverse": rb}}),
                );
                let j = &s.doc.assembly.joints[0];
                assert_eq!(j.exprs.angle.as_deref(), Some("jointTurn"));
                assert!((j.angle - 0.29670597283903605).abs() < 1e-10);
                for (origin, want) in [(&j.a, if ra { -Vec3::X } else { Vec3::X }), (&j.b, if rb { -Vec3::Y } else { Vec3::Y })] {
                    let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), origin).unwrap();
                    assert!(near(Vec3::new(m[0][0], m[0][1], m[0][2]), want));
                }
                assert!(near(place(&s, "B", Vec3::new(40.0, 10.0, 0.0)), Vec3::new(10.0, 10.0, 10.0)));
                // Fixed endpoints: the anchor plus or minus (cos(17deg), sin(17deg), 0).
                let expected = if ra == rb {
                    Vec3::new(10.956304755963036, 10.292371704722737, 10.0)
                } else {
                    Vec3::new(9.043695244036964, 9.707628295277263, 10.0)
                };
                assert!(near(place(&s, "B", Vec3::new(40.0, 11.0, 0.0)), expected), "{ra} {rb} {flip}");
            }
        }
    }
    // Primary references stay by name, including after clearing the secondary direction.
    run(&mut s, "joint.edit", json!({"joint": "Aligned", "a_alignment": null}));
    let j = &s.doc.assembly.joints[0];
    assert_eq!(j.a.occurrence, old.a.occurrence);
    assert!(
        matches!((&j.a.snap, &old.a.snap), (Snap::FaceCenter { face: a, x: Some(XRef::Dir(_)), .. }, Snap::FaceCenter { face: b, .. }) if a == b)
    );
    assert!(matches!(&j.b.snap, Snap::FaceCenter { x: Some(XRef::Planar { .. }), .. }));
}

#[test]
fn secondary_alignment_keeps_motion_values_limits_and_degrees_of_freedom() {
    for kind in [
        "rigid",
        "revolute",
        "slider",
        "cylindrical",
        "pin_slot",
        "planar",
        "ball",
        "parallel",
        "perpendicular",
        "angle",
        "point_on_plane",
        "point_on_line",
        "line_on_plane",
    ] {
        let (mut s, a, b, mut p) = alignment_boxes();
        p["type"] = json!(kind);
        p.as_object_mut().unwrap().remove("a_alignment");
        p.as_object_mut().unwrap().remove("b_alignment");
        run(&mut s, "joint.create", p);
        let n = s.doc.assembly.joints[0].values.len();
        for i in 0..n {
            run(&mut s, "joint.limits", json!({"joint": "Aligned", "index": i, "min": -20, "max": 20}));
        }
        let before = s.doc.assembly.joints[0].clone();
        let dof = run(&mut s, "joint.list", json!({}))["dof"].clone();
        run(&mut s, "joint.edit", json!({"joint": "Aligned", "a_alignment": {"face": a, "reverse": true}, "b_alignment": {"face": b}}));
        let after = &s.doc.assembly.joints[0];
        assert_eq!(
            (&after.values, &after.limits, &after.exprs, after.angle, after.offset),
            (&before.values, &before.limits, &before.exprs, before.angle, before.offset),
            "{kind}"
        );
        assert_eq!(run(&mut s, "joint.list", json!({}))["dof"], dof, "{kind}");
        run(
            &mut s,
            "joint.edit",
            json!({"joint":"Aligned","type":kind,"offset":before.offset,"flip":before.flip,
            "a_alignment":{"face":a,"reverse":false},"b_alignment":{"face":b}}),
        );
        let after = &s.doc.assembly.joints[0];
        assert_eq!((&after.values, &after.limits, &after.exprs), (&before.values, &before.limits, &before.exprs), "unchanged UI fields: {kind}");
    }
}

#[test]
fn secondary_alignment_invalid_edits_are_atomic() {
    let (mut s, a, b, p) = alignment_boxes();
    run(&mut s, "joint.create", p);
    let top = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), s.doc.find_component("A").unwrap(), Vec3::new(10.0, 10.0, 10.0), false)
        .unwrap();
    for alignment in [
        json!({"face": b}),
        json!({"face": "missing"}),
        json!({"face": top}),
        json!({"face": a, "reverse": "yes"}),
        json!({"face": a, "occurrence": "B"}),
        json!([0, 0, 0]),
    ] {
        let before = serde_json::to_value(&*s.doc).unwrap();
        assert!(s.execute("joint.edit", &json!({"joint": "Aligned", "angle": 90, "a_alignment": alignment})).is_err(), "{alignment}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    }
    let component = s.doc.find_component("A").unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [100,0,0]}))["occurrence"].clone();
    assert!(
        s.execute("joint.edit", &json!({"joint":"Aligned", "a_alignment":{"face":a,"occurrence":second}})).is_err(),
        "same definition, different occurrence is still a mismatch"
    );
    // An explicit point's x support remains independent; alignment UI doesn't turn it into a face.
    assert!(s.execute("joint.create", &json!({"type": "rigid", "a": {"occurrence": "A", "point": [0,0,0]}, "b": {"occurrence": "B", "point": [0,0,0]}, "a_alignment": {"face": a}})).is_err());
}

#[test]
fn secondary_alignment_roundtrips_and_reports_a_lost_reference() {
    let (mut s, _, b, p) = alignment_boxes();
    run(&mut s, "joint.create", p);
    let path = std::env::temp_dir().join(format!("solidcraft-secondary-alignment-{}.solidcraft", std::process::id()));
    run(&mut s, "file.save", json!({"path": path}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "parameters.change", json!({"name": "jointTurn", "expression": "32 deg"}));
    assert_eq!(s.doc.assembly.joints[0].exprs.angle.as_deref(), Some("jointTurn"));
    assert!((s.doc.assembly.joints[0].angle - 0.5585053606381855).abs() < 1e-10);
    let before = s.doc.assembly.joints[0].clone();
    run(&mut s, "joint.edit", json!({"joint": "Aligned", "b_alignment": {"face": b, "reverse": true}}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.joints[0], before);
    run(&mut s, "edit.redo", json!({}));
    let placed = place(&s, "B", Vec3::new(40.0, 10.0, 0.0));
    // A serialized reference which later disappears is reported, never replaced by nearby geometry.
    if let Snap::FaceCenter { x, .. } = &mut s.doc_mut().assembly.joints[0].a.snap {
        *x = Some(XRef::Planar { planar_face: "missing".into(), reverse: false });
    }
    let r = run(&mut s, "joint.solve", json!({}));
    assert_eq!(r["errors"].as_array().unwrap().len(), 1);
    assert!(near(place(&s, "B", Vec3::new(40.0, 10.0, 0.0)), placed));
    let r = run(&mut s, "joint.edit", json!({"joint":"Aligned", "a_alignment":null}));
    assert_eq!(r["errors"].as_array().unwrap().len(), 0);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn secondary_alignment_follows_a_parametric_guide_face_instead_of_a_captured_vector() {
    let (mut s, _, _, mut p) = alignment_boxes();
    run(&mut s, "component.activate", json!({"component":"A"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[70,0,0],"body_name":"Guide","operation":"new"}));
    run(&mut s, "parameters.change", json!({"name":"guideTurn","expression":"0 deg"}));
    run(&mut s, "solid.move", json!({"bodies":["Guide"],"axis":[0,0,1],"angle":"guideTurn"}));
    let component = s.doc.find_component("A").unwrap();
    let face = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), component, Vec3::new(80.0, 5.0, 5.0), false).unwrap();
    p["a_alignment"] = json!({"face":face});
    run(&mut s, "joint.create", p);
    // Fixed endpoint oracles include the authored 17deg joint turn: 57deg, -8deg and 97deg.
    for (degrees, expected) in [
        (40.0, Vec3::new(10.544639035015027, 10.838670567945424, 10.0)),
        (-25.0, Vec3::new(10.990268068741571, 9.860826899039934, 10.0)),
        (80.0, Vec3::new(9.878130656594853, 10.992546151641322, 10.0)),
    ] {
        run(&mut s, "parameters.change", json!({"name":"guideTurn","expression":format!("{degrees} deg")}));
        let r = run(&mut s, "joint.solve", json!({}));
        assert_eq!(r["errors"].as_array().unwrap().len(), 0, "{r}");
        assert!(near(place(&s, "B", Vec3::new(40.0, 11.0, 0.0)), expected), "{degrees}");
        assert!(near(place(&s, "B", Vec3::new(40.0, 10.0, 0.0)), Vec3::new(10.0, 10.0, 10.0)));
    }
}

#[test]
fn secondary_alignment_on_round_origins_keeps_the_named_end_as_geometry_changes() {
    let mut s = tray();
    let named = |component, point| {
        solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), s.doc.find_component(component).unwrap(), point, false).unwrap()
    };
    let a = named("Tray", Vec3::new(300.0, 50.0, 0.5));
    let b = named("Bracket", Vec3::new(120.0, 210.0, 10.0));
    run(
        &mut s,
        "joint.create",
        json!({"type":"rigid","angle":0,"name":"RoundAligned",
        "a":{"occurrence":"Tray","circle":[283,50,0.8]},"b":{"occurrence":"Bracket","circle":[113,210,0.4]},
        "a_alignment":{"face":a},"b_alignment":{"face":b}}),
    );
    on_the_hole(&s, 300.0);
    let old = s.doc.assembly.joints[0].clone();
    let Snap::CircleCenter { face: Some(wall), .. } = &old.a.snap else { panic!("named round origin") };
    assert!(
        s.execute("joint.edit", &json!({"joint":"RoundAligned", "a_alignment":{"face":wall}})).is_err(),
        "a cylindrical alignment face must not become a captured direction"
    );
    width(&mut s, 330.0);
    on_the_hole(&s, 330.0);
    for (before, after) in [(&old.a, &s.doc.assembly.joints[0].a), (&old.b, &s.doc.assembly.joints[0].b)] {
        assert!(
            matches!((&before.snap,&after.snap),(Snap::CircleCenter{face:a,end:ae,..},Snap::CircleCenter{face:b,end:be,x:Some(XRef::Planar{..}),..}) if a==b && ae==be)
        );
    }
}

/// A tray: a 1 mm plate `W` wide (a parameter, 300 mm to start) and 100 deep, with a 6 mm hole
/// 20 mm in from its right edge (an expression); grounded. A bracket: a 20 x 20 x 2 foot with a
/// 6 mm hole in its middle and a 15 mm upright along its +X edge, so a turn shows.
fn tray() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "300 mm"}));
    run(&mut s, "component.create", json!({"name": "Tray"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 100, "height": 1, "corner": [0, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": ["W - 20 mm", 50, 1], "diameter": 6}));
    let tray = occ(&s, "Tray");
    run(&mut s, "occurrence.ground", json!({"occurrence": tray, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 2, "corner": [100, 200, 0]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 20, "height": 15, "corner": [118, 200, 0], "operation": "join"}));
    run(&mut s, "solid.hole", json!({"position": [110, 210, 2], "diameter": 6}));
    s
}

fn width(s: &mut Session, w: f64) {
    run(s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
    let r = run(s, "joint.solve", json!({}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "W = {w}: {r}");
}

/// The bracket sits on the tray's top, its hole on the tray's hole and its upright toward +X.
fn on_the_hole(s: &Session, w: f64) {
    let hole = place(s, "Bracket", Vec3::new(110.0, 210.0, 0.0));
    assert!(near(hole, Vec3::new(w - 20.0, 50.0, 1.0)), "W = {w}: the bracket's hole is at {hole:?}");
    let upright = place(s, "Bracket", Vec3::new(119.0, 210.0, 15.0));
    assert!(near(upright, Vec3::new(w - 11.0, 50.0, 16.0)), "W = {w}: the upright's top is at {upright:?}");
}

fn origin(s: &Session, joint: &str, a: bool) -> Snap {
    let j = s.doc.assembly.joints.iter().find(|j| j.name == joint).map(|j| if a { &j.a } else { &j.b });
    j.map(|o| o.snap.clone()).unwrap_or(Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None })
}

#[test]
fn a_bracket_on_a_hole_in_thin_plate_stays_on_it_as_the_plate_widens() {
    let mut s = tray();
    // Picks inside the 1 mm wall of the tray's hole (nearer its top) and the 2 mm wall of the
    // bracket's (nearer its bottom); both x along +X.
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Mount",
               "a": {"occurrence": "Tray", "circle": [283, 50, 0.8], "x": [1, 0, 0]},
               "b": {"occurrence": "Bracket", "circle": [113, 210, 0.4], "x": [1, 0, 0]}}),
    );
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    on_the_hole(&s, 300.0);
    // Both origins are kept by their wall's name and their end's (the tray's top face, the
    // bracket's bottom one).
    for a in [true, false] {
        let snap = origin(&s, "Mount", a);
        assert!(matches!(&snap, Snap::CircleCenter { face: Some(_), end: Some(_), x: Some(XRef::Dir(_)), .. }), "{snap:?}");
    }
    for w in WIDTHS {
        width(&mut s, w);
        on_the_hole(&s, w);
    }
    // Saved and opened again, it still follows.
    let dir = std::env::temp_dir().join(format!("solidcraft-joint-faces-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("tray.json").to_string_lossy().to_string();
    run(&mut s, "file.save", json!({"path": path}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    for w in [330.0, 510.0] {
        width(&mut s, w);
        on_the_hole(&s, w);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_circle_given_by_its_centre_follows_its_hole() {
    let mut s = tray();
    // The centres of the tray hole's top rim and the bracket hole's bottom rim.
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Mount",
               "a": {"occurrence": "Tray", "circle": [280, 50, 1], "x": [1, 0, 0]},
               "b": {"occurrence": "Bracket", "circle": [110, 210, 0], "x": [1, 0, 0]}}),
    );
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    let snap = origin(&s, "Mount", true);
    assert!(matches!(&snap, Snap::CircleCenter { face: Some(_), end: Some(_), .. }), "a centre names its face and end: {snap:?}");
    on_the_hole(&s, 300.0);
    for w in WIDTHS {
        width(&mut s, w);
        on_the_hole(&s, w);
    }
}

/// The name `model.faces` gives the face of `component`'s body holding `p` (component coordinates).
fn face_name(s: &mut Session, component: &str, p: Vec3) -> String {
    let st = s.model.state();
    let c = s.doc.find_component(component).unwrap_or(0);
    solidcraft_doc::joints::face_name_at(&s.doc, &st, c, p, false).unwrap_or_default()
}

#[test]
fn origins_take_faces_by_name_and_an_end_and_turn_by_name() {
    let mut s = tray();
    let wall = face_name(&mut s, "Tray", Vec3::new(283.0, 50.0, 0.5));
    let top = face_name(&mut s, "Tray", Vec3::new(150.0, 50.0, 1.0));
    let bottom = face_name(&mut s, "Tray", Vec3::new(150.0, 50.0, 0.0));
    let right = face_name(&mut s, "Tray", Vec3::new(300.0, 50.0, 0.5));
    let foot = face_name(&mut s, "Bracket", Vec3::new(113.0, 210.0, 1.0));
    let under = face_name(&mut s, "Bracket", Vec3::new(105.0, 205.0, 0.0));
    assert!(![&wall, &top, &bottom, &right, &foot, &under].iter().any(|n| n.is_empty()));
    // A round end by the wall's name and the face it opens onto; x along the tray's right end
    // face's normal (+X).
    run(&mut s, "joint.origin", json!({"name": "Hole", "circle": wall, "end": top, "x": right}));
    let r = run(&mut s, "joint.create", json!({"type": "rigid", "name": "Mount", "a": "Hole", "b": {"circle": foot, "end": under, "x": [1, 0, 0]}}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    on_the_hole(&s, 300.0);
    for w in [304.0, 400.0, 510.0] {
        width(&mut s, w);
        on_the_hole(&s, w);
    }
    // The other end: the bracket hangs under the plate (its foot's underside on the plate's).
    run(&mut s, "joint.origin", json!({"name": "Under", "circle": wall, "end": bottom, "x": right}));
    run(&mut s, "joint.delete", json!({"joint": "Mount"}));
    run(&mut s, "joint.create", json!({"type": "rigid", "name": "Hung", "a": "Under", "b": {"circle": foot, "end": under, "x": [1, 0, 0]}}));
    let hole = place(&s, "Bracket", Vec3::new(110.0, 210.0, 0.0));
    assert!(near(hole, Vec3::new(490.0, 50.0, 0.0)), "{hole:?}");
    assert!(place(&s, "Bracket", Vec3::new(119.0, 210.0, 15.0)).z < -10.0);
    // An end the hole doesn't have, a missing face and a bad x are refused.
    for bad in [
        json!({"circle": wall, "end": right}),
        json!({"circle": "F999:nothing"}),
        json!({"circle": wall, "x": "F999:nothing"}),
        json!({"circle": wall, "x": [0, 0, 0]}),
        json!({"face": [10, 10, 1], "end": top}),
    ] {
        assert!(s.execute("joint.origin", &bad).is_err(), "{bad}");
    }
}

/// #45508: a joint origin made from a round wall's name alone takes the same end of the wall whatever
/// its size. It took the end the display mesh's roomiest triangle was nearer: the lower one of a pin of
/// radius 5 mm and height 7.3 mm, the upper one at 10 mm.
#[test]
fn an_origin_by_a_round_walls_name_takes_the_same_end_at_any_size() {
    for height in [3.0, 7.3, 10.0, 20.0, 61.7] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": height, "body_name": "Pin"}));
        run(&mut s, "joint.origin", json!({"circle": "F1:side", "name": "Seat"}));
        let snap = &s.doc.assembly.origins.iter().find(|o| o.name == "Seat").unwrap().origin.snap;
        let Snap::CircleCenter { end: Some(end), .. } = snap else { panic!("a round end with its name: {snap:?}") };
        assert_eq!(end, "F1:bottom", "height {height}");
    }
}

/// A face split by a cut whose edge runs in many segments is named after the faces around its
/// piece (`<face>#[<face>,…]`): several hundred characters. Such a name, as `model.faces` gives
/// it, is taken for a face centre and as a round end (it was refused over 512 characters).
#[test]
fn origins_take_a_long_piece_name() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Tray"}));
    run(&mut s, "solid.box", json!({"length": 300, "width": 100, "height": 1, "corner": [0, 0, 0]}));
    // A slot across the tray whose left edge zigzags in 60 segments: the top left of it names them all.
    let mut zig: Vec<[f64; 2]> = (0..=60).map(|i| [140.0 + f64::from(i % 2) * 4.0, -10.0 + 2.0 * f64::from(i)]).collect();
    zig.extend([[170.0, 110.0], [170.0, -10.0]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Zig"}));
    run(&mut s, "sketch.line", json!({"points": zig, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Zig", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [50, 50, 1], "diameter": 6}));
    let tray = occ(&s, "Tray");
    run(&mut s, "occurrence.ground", json!({"occurrence": tray, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 2, "corner": [100, 200, 0]}));
    run(&mut s, "solid.hole", json!({"position": [110, 210, 2], "diameter": 6}));
    let top = face_name(&mut s, "Tray", Vec3::new(20.0, 20.0, 1.0));
    // Split-face names are bounded at 512 bytes (#5860), so the name is as long as a piece name gets;
    // joints take far more than that (`MAX_FACE_NAME`), so none is refused for its length.
    assert!(top.len() > 400 && top.len() <= 512, "{}: {top}", top.len());
    let wall = face_name(&mut s, "Tray", Vec3::new(53.0, 50.0, 0.5));
    let foot = face_name(&mut s, "Bracket", Vec3::new(113.0, 210.0, 1.0));
    let under = face_name(&mut s, "Bracket", Vec3::new(105.0, 205.0, 0.0));
    run(&mut s, "joint.origin", json!({"name": "Top", "face": top}));
    run(&mut s, "joint.origin", json!({"name": "Hole", "circle": wall, "end": top, "x": [1, 0, 0]}));
    let r = run(&mut s, "joint.create", json!({"type": "rigid", "a": "Hole", "b": {"circle": foot, "end": under, "x": [1, 0, 0]}}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    let hole = place(&s, "Bracket", Vec3::new(110.0, 210.0, 0.0));
    assert!(near(hole, Vec3::new(50.0, 50.0, 1.0)), "{hole:?}");
    // Names stay bounded.
    let huge = format!("F1:+z#[{}]", "F2:side:l1,".repeat(2_000));
    assert!(s.execute("joint.origin", &json!({"name": "Huge", "face": huge})).is_err());
}

#[test]
fn a_face_centre_by_name_follows_its_face() {
    let mut s = tray();
    let right = face_name(&mut s, "Tray", Vec3::new(300.0, 50.0, 0.5));
    run(&mut s, "joint.origin", json!({"name": "End", "face": right, "x": [0, 1, 0]}));
    let frame = |s: &Session| {
        let o = s.doc.assembly.origins.iter().find(|o| o.name == "End").map(|o| o.origin.clone());
        o.and_then(|o| solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o).ok())
    };
    for w in [300.0, 330.0, 510.0] {
        width(&mut s, w);
        let m = frame(&s).unwrap_or(solidcraft_doc::IDENTITY);
        let (o, x, z) = (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[0][0], m[0][1], m[0][2]), Vec3::new(m[2][0], m[2][1], m[2][2]));
        assert!(near(o, Vec3::new(w, 50.0, 0.5)) && near(z, Vec3::X) && near(x, Vec3::Y), "W = {w}: {o:?} {x:?} {z:?}");
    }
}

#[test]
fn an_origin_without_an_end_or_turn_opens_as_before() {
    // A design saved before origins named their end and turn: the snap reads without them.
    let snap: Snap = serde_json::from_value(json!({"type": "circle_center", "pick": [1, 2, 3], "face": "F1:side"})).unwrap_or(Snap::Point {
        point: Vec3::ZERO,
        z: None,
        x: None,
        slot_faces: None,
    });
    assert_eq!(snap, Snap::CircleCenter { pick: Vec3::new(1.0, 2.0, 3.0), face: Some("F1:side".into()), end: None, past_chamfer: false, x: None });
    let back: Value = serde_json::to_value(&snap).unwrap_or_default();
    assert_eq!(back, json!({"type": "circle_center", "pick": [1.0, 2.0, 3.0], "face": "F1:side"}));
    let turned = Snap::FaceCenter { pick: Vec3::ZERO, face: None, x: Some(XRef::Face { face: "F2:+x".into(), pick: None }), mesh_centre: false };
    let v = serde_json::to_value(&turned).unwrap_or_default();
    assert_eq!(v["x"], json!({"face": "F2:+x"}));
    assert_eq!(serde_json::from_value::<Snap>(v).ok(), Some(turned));
}

/// The frame a named joint origin resolves to: its origin and z.
fn origin_frame(s: &Session, name: &str) -> Option<(Vec3, Vec3)> {
    let o = s.doc.assembly.origins.iter().find(|o| o.name == name)?;
    let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o.origin).ok()?;
    Some((Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2])))
}

#[test]
fn a_round_origin_saved_without_an_end_takes_the_end_it_took_before() {
    // A plate `T` thick (5 mm) with a 6 mm hole through it, and two round origins as builds
    // before `end` saved them (no `end`, no `x`): picks on the hole's wall 4 mm and 1 mm up.
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "5 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": "T", "corner": [0, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, "T"], "diameter": 6}));
    let wall = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), 0, Vec3::new(23.0, 20.0, 2.5), true).unwrap_or_default();
    assert!(!wall.is_empty());
    for (name, z) in [("High", 4.0), ("Low", 1.0)] {
        let saved = json!({"name": name, "origin": {"occurrence": 0, "snap": {"face": wall, "pick": [23.0, 20.0, z], "type": "circle_center"}}});
        let o: solidcraft_doc::joints::NamedOrigin = serde_json::from_value(saved).unwrap_or_else(|e| panic!("{e}"));
        s.doc_mut().assembly.origins.push(o);
    }
    let dir = std::env::temp_dir().join(format!("solidcraft-joint-end-tie-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("plate.json").to_string_lossy().to_string();
    run(&mut s, "file.save", json!({"path": path}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    let _ = std::fs::remove_dir_all(&dir);
    let (top, bottom) = (|t: f64| (Vec3::new(20.0, 20.0, t), Vec3::Z), (Vec3::new(20.0, 20.0, 0.0), -Vec3::Z));
    // Where the pick is nearer one end, that end; midway along the wall (the plate 8 mm thick
    // for the pick 4 mm up, 2 mm for the one 1 mm up), the bottom end, as those builds took.
    for (t, high, low) in [(5.0, Some(top(5.0)), bottom), (8.0, Some(bottom), bottom), (2.0, None, bottom), (5.0, Some(top(5.0)), bottom)] {
        run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{t} mm")}));
        for (name, want) in [("High", high), ("Low", Some(low))] {
            let Some((o, z)) = want else { continue };
            let got = origin_frame(&s, name);
            // Exact rims determine the end, but evaluating the axis and applying
            // the frame can round its coordinates. Keep the original geometric
            // comparison rather than requiring bitwise equality to integer inputs.
            assert!(got.is_some_and(|(go, gz)| near(go, o) && near(gz, z)), "T = {t}, {name}: {got:?}, expected {o:?} {z:?}");
        }
    }
}

/// 0.30 and older built a hole's wall in pieces (`F2:bore:side:1`, `F2:bore:side:0#2`); it is one
/// face now. A joint saved on a piece keeps its place in the hole (#4407), and one under an
/// old index whose pick lies off the wall, or whose hole is gone, still asks for the face to be
/// picked again.
#[test]
fn a_joint_saved_on_a_piece_of_a_hole_wall_is_found_on_the_whole_wall() {
    // A plate from x = 0 to 8 with a counterbored 6.4 mm hole along -x at y = 15, z = 28.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 8, "width": 30, "height": 58, "corner": [0, 0, 0]}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [8, 15, 28], "direction": [-1, 0, 0], "diameter": 6.4, "depth": 12,
            "type": "counterbore", "cb_diameter": 11, "cb_depth": 6}),
    );
    let wall = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), 0, Vec3::new(1.0, 15.0, 31.2), true).unwrap_or_default();
    assert_eq!(wall, "F2:bore:side:0");
    let resolve = |s: &Session, face: &str, pick: [f64; 3]| {
        let snap: Snap = serde_json::from_value(json!({"type": "circle_center", "pick": pick, "face": face})).unwrap_or_else(|e| panic!("{e}"));
        solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &solidcraft_doc::joints::JointOrigin::new(0, snap))
            .map_err(|e| e.to_string())
    };
    let on = [1.0, 15.0, 31.2];
    let whole = resolve(&s, &wall, on).unwrap_or_else(|e| panic!("{e}"));
    // The rim nearer the pick: the plate's back at x = 0, looking out of it.
    assert!(near(solidcraft_doc::apply_point(&whole, Vec3::ZERO), Vec3::new(0.0, 15.0, 28.0)), "{whole:?}");
    assert!(near(solidcraft_doc::apply_vector(&whole, Vec3::Z), -Vec3::X), "{whole:?}");
    for piece in ["F2:bore:side:1", "F2:bore:side:0#2"] {
        assert_eq!(resolve(&s, piece, on), Ok(whole), "{piece}");
    }
    // Off the wall: a piece numbered `#2` still names its wall, as the wall's own name does; one
    // under an old index is known by its place alone.
    let off = [1.0, 15.0, 45.0];
    assert_eq!(resolve(&s, "F2:bore:side:0#2", off), resolve(&s, &wall, off));
    let lost = resolve(&s, "F2:bore:side:1", off).err().unwrap_or_default();
    assert!(lost.contains("no longer exists"), "{lost}");
    // With the end it was saved with gone, neither end stands for it on a piece's wall.
    let snap: Snap = serde_json::from_value(json!({"type": "circle_center", "pick": on, "face": "F2:bore:side:1", "end": "F9:+x"})).unwrap();
    let origin = solidcraft_doc::joints::JointOrigin::new(0, snap);
    let ended = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &origin).unwrap_err().to_string();
    assert!(ended.contains("`F9:+x` no longer exists"), "{ended}");
    run(&mut s, "timeline.delete", json!({"feature": 2}));
    let gone = resolve(&s, "F2:bore:side:1", on).err().unwrap_or_default();
    assert!(gone.contains("no longer exists"), "{gone}");
}

/// `countersunk-joint-0.30.1.sc`, saved by the 0.30.1 release: a plate `T` = 14.03 mm thick with a
/// countersunk 6.5 mm through hole at (32.36, 25.55), 12.5 mm at 90 degrees, and a screw jointed to
/// each half of its wall at z = 8.4: `J0` saved as `F4:bore:side:1` ending at `F4:csink:side:1`, `J1`
/// as `side:0` of both. The countersink is (12.5 - 6.5) / 2 = 3 mm deep, so both screws sit at
/// z = T - 3 looking up. In a plate 25.43 mm thick the saved point is nearer the other side of the
/// plate, and the joint went there (#39106 review).
#[test]
fn a_joint_saved_by_0_30_1_under_a_countersink_stays_there_in_a_thicker_plate() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/countersunk-joint-0.30.1.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let seats = |s: &mut Session, thickness: f64| {
        let joints = run(s, "joint.inspect", json!({}))["joints"].clone();
        for joint in ["J0", "J1"] {
            let a = &joints.as_array().unwrap().iter().find(|j| j["name"] == joint).unwrap()["a"];
            let at =
                |key: &str| Vec3::from(serde_json::from_value::<[f64; 3]>(a["frame"][key].clone()).unwrap_or_else(|e| panic!("{joint}: {e}: {a}")));
            assert!(near(at("origin"), Vec3::new(32.36, 25.55, thickness - 3.0)), "{joint}, {thickness} thick: {a}");
            assert!(near(at("z"), Vec3::Z), "{joint}, {thickness} thick: {a}");
        }
    };
    seats(&mut s, 14.03);
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "25.43 mm"}));
    seats(&mut s, 25.43);
}

/// `joint-half-disc-centre-0.69.0.sc`, saved by the 0.69.0 release (`solidcraft-cli run --save`): a
/// half disc of radius 500, `H` = 5 mm thick, and a pin (its bottom's middle at (1501, 1501, 20) of its
/// component) joined by `Mount` to the centre of the disc's flat top. 0.69.0 took that centre from the
/// mesh and measured the pin at (0.034279667, 211.771690495); the exact centre is 4 r / (3 pi) =
/// 212.206590789 from the straight edge. The pin stays where 0.69.0 saved it when the design opens,
/// is rebuilt, saved and opened again and gets another thickness (0.69.0 measures it there too, at
/// 3 mm, where today's display mesh has more points on the rim) or offset. With the face picked again
/// it goes to the exact centre, as a new joint does (#39653).
#[test]
fn a_part_at_a_curved_faces_centre_stays_where_0_69_0_saved_it_until_picked_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joint-half-disc-centre-0.69.0.sc");
    let seated = |s: &Session, want: Vec3, when: &str| {
        let at = place(s, "Pin", Vec3::new(1501.0, 1501.0, 20.0));
        assert!(near(at, want), "{when}: {at:?}, not {want:?}");
    };
    let saved = |z: f64| Vec3::new(0.034_279_667, 211.771_690_495, z);
    let exact = |z: f64| Vec3::new(0.0, 2000.0 / (3.0 * std::f64::consts::PI), z);
    // As a window opens it, the saved model first, and as a script does.
    for windowed in [true, false] {
        let mut s = Session::default();
        if windowed {
            s.open_stale = Some(Box::new(|_| {}));
        }
        run(&mut s, "doc.open", json!({"path": path}));
        seated(&s, saved(5.0), "opened");
        s.settle_recheck(true);
        seated(&s, saved(5.0), "rebuilt");
        run(&mut s, "joint.solve", json!({}));
        seated(&s, saved(5.0), "solved");

        let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        s.refresh();
        seated(&s, saved(5.0), "saved and opened again");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "3 mm"}));
        seated(&s, saved(3.0), "3 mm thick");
        run(&mut s, "joint.edit", json!({"joint": "Mount", "offset": 2}));
        seated(&s, saved(5.0), "2 mm off the face");

        let half = occ(&s, "Half");
        run(&mut s, "joint.edit", json!({"joint": "Mount", "offset": 0, "a": {"occurrence": half, "face": [0, 250, 3]}}));
        seated(&s, exact(3.0), "picked again");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "5 mm"}));
        seated(&s, exact(5.0), "picked again, 5 mm thick");
    }
}

/// The same file as `solidcraft-cli run --in` opens it ([`Session::opened_container_at`]): this shows
/// every part at its saved place and solves the joints at the first change after that. There 0.72.0
/// moved the pin to the exact centre, (0, 212.206591); at 4 mm thick 0.69.0 has it where it was, at
/// (0.034280, 211.771690) (#39653). (The plate's cut is 6 mm deep: a thicker one is a full disc on top.)
#[test]
fn a_part_at_a_curved_faces_centre_stays_there_at_the_first_change_after_run_in() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joint-half-disc-centre-0.69.0.sc");
    let bytes = std::fs::read(&path).unwrap();
    let (mut s, warnings) = Session::opened_container_at(&bytes, path.to_str().unwrap(), Default::default(), true).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let seated = |s: &Session, z: f64, when: &str| {
        let at = place(s, "Pin", Vec3::new(1501.0, 1501.0, 20.0));
        assert!(near(at, Vec3::new(0.034_279_667, 211.771_690_495, z)), "{when}: {at:?}");
    };
    seated(&s, 5.0, "opened");
    for (thickness, z) in [("4 mm", 4.0), ("3 mm", 3.0)] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": thickness}));
        seated(&s, z, thickness);
    }
}

#[test]
fn origins_on_a_body_placed_by_an_offset_agree_named_or_not() {
    // A plate made at the origin, then placed by an offset (turned a quarter about x, moved):
    // a body moved in from another component keeps its geometry where it was made.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 5], "diameter": 6}));
    let offset = solidcraft_doc::rigid(Vec3::new(7.0, 0.0, 3.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2);
    s.doc_mut().body_offsets.insert("Plate".into(), offset);
    s.refresh();
    let at = |p: Vec3| solidcraft_doc::apply_point(&offset, p);
    let up = solidcraft_doc::apply_vector(&offset, Vec3::Z);
    let st = s.model.state();
    let (top_pick, wall_pick) = (at(Vec3::new(10.0, 10.0, 5.0)), at(Vec3::new(23.0, 20.0, 4.0)));
    let top = solidcraft_doc::joints::face_name_at(&s.doc, &st, 0, top_pick, false);
    let wall = solidcraft_doc::joints::face_name_at(&s.doc, &st, 0, wall_pick, true);
    assert!(top.is_some() && wall.is_some(), "{top:?} {wall:?}");
    let resolve = |snap: Snap| {
        let o = solidcraft_doc::joints::JointOrigin::new(0, snap);
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &st, &o).unwrap_or_else(|e| panic!("{e}"));
        (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]))
    };
    // The top face's centre: by its name, and by the point alone.
    let named = resolve(Snap::FaceCenter { pick: top_pick, face: top, x: None, mesh_centre: false });
    let unnamed = resolve(Snap::FaceCenter { pick: top_pick, face: None, x: None, mesh_centre: false });
    assert!(near(named.0, unnamed.0) && near(named.1, unnamed.1), "{named:?} {unnamed:?}");
    assert!(near(named.1, up) && (named.0 - at(Vec3::new(0.0, 0.0, 5.0))).dot(up).abs() < 1e-6, "{named:?}");
    // The hole's top end (the pick nearer it): by the wall's name, and by the point alone.
    let named = resolve(Snap::CircleCenter { pick: wall_pick, face: wall, end: None, past_chamfer: false, x: None });
    let unnamed = resolve(Snap::CircleCenter { pick: wall_pick, face: None, end: None, past_chamfer: false, x: None });
    assert!(near(named.0, unnamed.0) && near(named.1, unnamed.1), "{named:?} {unnamed:?}");
    assert!(near(named.0, at(Vec3::new(20.0, 20.0, 5.0))) && near(named.1, up), "{named:?}");
}

#[test]
fn a_round_origin_keeps_its_end_when_the_face_it_opens_onto_gets_other_neighbours() {
    // A plate `T` thick with a groove across its top (so the top face is in pieces, each named
    // by the faces round it), a small hole and a 6 mm hole in the left piece. The origin is
    // picked on the 6 mm hole's wall near the top, and names the top piece as its end.
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "2 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 100, "height": "T", "corner": [0, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 100, "height": 1, "corner": [28, 0, "T - 1 mm"], "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [10, 50, "T"], "diameter": 4}));
    let small = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "solid.hole", json!({"position": [20, 50, "T"], "diameter": 6}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.origin", json!({"occurrence": "Plate", "circle": [23, 50, 1.6], "name": "O"}));
    let top = |s: &Session| {
        let o = s.doc.assembly.origins.iter().find(|o| o.name == "O").map(|o| o.origin.clone());
        o.and_then(|o| solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o).ok()).map(|m| (m[3][2], m[2][2]))
    };
    assert_eq!(top(&s), Some((2.0, 1.0)));
    // Thicker, the pick is nearer the bottom; without the small hole the top piece is named by
    // fewer faces. The origin stays on the top.
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "4 mm"}));
    run(&mut s, "timeline.suppress", json!({"feature": small, "suppressed": true}));
    let (z, dz) = top(&s).unwrap_or_default();
    assert!((z - 4.0).abs() < 1e-9 && (dz - 1.0).abs() < 1e-9, "{z} {dz}");
}

#[test]
fn a_face_centre_stays_put_when_a_hole_in_its_face_moves_or_goes() {
    // A 200 x 100 plate with a 20 mm hole at `HX` in its top face, and an origin at the top
    // face's centre, by the face's name and by a point alone. Moving the hole or suppressing it
    // changes the face's area, not its outline: the origin stays at the outline's middle.
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "HX", "expression": "60 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 100, "height": 2, "corner": [0, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": ["HX", 50, 2], "diameter": 20, "name": "H"}));
    let pick = Vec3::new(150.0, 80.0, 2.0);
    let top = face_name(&mut s, "Plate", pick);
    run(&mut s, "joint.origin", json!({"name": "Top", "face": top}));
    let by_point = |s: &Session| {
        let o = solidcraft_doc::joints::JointOrigin::new(occ(s, "Plate"), Snap::FaceCenter { pick, face: None, x: None, mesh_centre: false });
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o).ok()?;
        Some((Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2])))
    };
    let mut seen = vec![(origin_frame(&s, "Top"), by_point(&s))];
    for (cmd, p) in [
        ("parameters.change", json!({"name": "HX", "expression": "80 mm"})),
        ("timeline.suppress", json!({"feature": "H", "suppressed": true})),
        ("parameters.change", json!({"name": "HX", "expression": "40 mm"})),
        ("timeline.suppress", json!({"feature": "H", "suppressed": false})),
    ] {
        run(&mut s, cmd, p);
        seen.push((origin_frame(&s, "Top"), by_point(&s)));
    }
    for (i, f) in seen.iter().enumerate() {
        for (o, z) in [f.0, f.1].map(|f| f.unwrap_or((Vec3::ZERO, Vec3::ZERO))) {
            assert!(near(o, Vec3::new(100.0, 50.0, 2.0)) && near(z, Vec3::Z), "step {i}: {f:?}");
        }
    }
}

// ---- Two arms jointed together, the arm part edited: every joint type keeps its origins
// together, for each way the joint dialog picks an origin, inside one design and through a link.

/// The arm: a plate `L` × 20 × `T` (100 × 20 × 5 to start) along +X from the origin, with a Ø 6
/// hole through it at x = `HX` (10) and another 10 mm in from its far end. Made at the active
/// component.
pub(crate) fn arm_part(s: &mut Session) {
    for (name, e) in [("T", "5 mm"), ("L", "100 mm"), ("HX", "10 mm")] {
        run(s, "parameters.add", json!({"name": name, "expression": e}));
    }
    run(s, "solid.box", json!({"length": "L", "width": 20, "height": "T", "corner": [0, -10, 0], "body_name": "Arm"}));
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 100, "base": ["HX", 0, -50], "operation": "cut"}));
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 100, "base": ["L - 10 mm", 0, -50], "operation": "cut"}));
}

/// The arm's edits, (parameter, value), applied in turn: thicker (A's top face moves along the
/// joint's axis, as does B's bottom hole rim relative to A), A's hole moves sideways, and the arm
/// grows so its far end (B's hole, edge and corner) moves sideways.
pub(crate) const ARM_EDITS: [(&str, f64); 4] = [("T", 12.0), ("HX", 15.0), ("L", 140.0), ("T", 3.0)];

/// The joint types tried (each between its own pair of arms) and as-built.
pub(crate) const ARM_KINDS: [&str; 9] = ["rigid", "revolute", "slider", "cylindrical", "pin_slot", "planar", "ball", "point_on_plane", "as_built"];

/// How the joint dialog picks an origin on arm A's top (a) and arm B's bottom (b), as world
/// params, for the arms at A (0, y, 0) and B (0, y + 60, 0) in the arm's starting size.
pub(crate) fn arm_origins(form: &str, y: f64) -> (serde_json::Value, serde_json::Value) {
    let b = y + 60.0;
    match form {
        // A hole's rim (a round edge): its centre and the way out of the material.
        "rim" => (json!({"circle": [10, y, 5], "z": [0, 0, 1]}), json!({"circle": [90, b, 0], "z": [0, 0, -1]})),
        // A hole's wall.
        "wall" => (json!({"circle": [13, y, 4]}), json!({"circle": [93, b, 1]})),
        // The plate's top and bottom faces.
        "face" => (json!({"face": [50, y + 5.0, 5]}), json!({"face": [50, b + 5.0, 0]})),
        // A straight edge: its middle, z along it.
        "edge" => (json!({"edge": [50, y + 10.0, 5], "z": [1, 0, 0]}), json!({"edge": [50, b + 10.0, 0], "z": [1, 0, 0]})),
        // A corner (a vertex), z along the part's +Z.
        _ => (
            json!({"edge": [100, y + 10.0, 5], "corner": [100, y + 10.0, 5], "z": [0, 0, 1]}),
            json!({"edge": [100, b + 10.0, 0], "corner": [100, b + 10.0, 0], "z": [0, 0, 1]}),
        ),
    }
}

pub(crate) const ARM_FORMS: [&str; 5] = ["rim", "wall", "face", "edge", "corner"];

/// One joint of each of [`ARM_KINDS`] between arm pairs `pairs` (A, B occurrences), its origins
/// picked as `form` picks them.
pub(crate) fn joint_arms(s: &mut Session, form: &str, pairs: &[(u64, u64)]) {
    for (k, (kind, (a, b))) in ARM_KINDS.iter().zip(pairs).enumerate() {
        let (mut pa, mut pb) = arm_origins(form, 120.0 * k as f64);
        pa["occurrence"] = json!(a);
        pb["occurrence"] = json!(b);
        let name = format!("{form}-{kind}");
        let r = if *kind == "as_built" {
            run(s, "joint.as_built", json!({"type": "rigid", "name": name, "a": a, "b": b, "at": pa}))
        } else {
            run(s, "joint.create", json!({"type": kind, "name": name, "a": pa, "b": pb}))
        };
        assert_eq!(r["errors"], json!([]), "{name}: {r}");
    }
}

/// The arm's size as edited so far: T, HX, L (mm).
pub(crate) fn arm_size(edits: &[(&str, f64)]) -> (f64, f64, f64) {
    let at = |n: &str, d: f64| edits.iter().rev().find(|(m, _)| *m == n).map_or(d, |(_, v)| *v);
    (at("T", 5.0), at("HX", 10.0), at("L", 100.0))
}

/// Where `form` picked A's and B's origins, on the arm as it is now (T, HX, L): component
/// coordinates of the geometry itself (the hole's rim, the plate's top face's centre, …).
fn arm_spots(form: &str, (t, hx, l): (f64, f64, f64)) -> (Vec3, Vec3) {
    match form {
        "rim" | "wall" => (Vec3::new(hx, 0.0, t), Vec3::new(l - 10.0, 0.0, 0.0)),
        "face" => (Vec3::new(l / 2.0, 0.0, t), Vec3::new(l / 2.0, 0.0, 0.0)),
        "edge" => (Vec3::new(l / 2.0, 10.0, t), Vec3::new(l / 2.0, 10.0, 0.0)),
        _ => (Vec3::new(l, 10.0, t), Vec3::new(l, 10.0, 0.0)),
    }
}

/// Each joint between `pairs` checked against the arm's geometry as it is now (`size`): A's
/// origin is on the rim, face, edge or corner it was picked on; B's is on its own and sits on
/// A's, z against z (point-on-plane: on A's plane; as-built: B keeps its place from A's
/// origin). The joints that aren't, with why.
pub(crate) fn arms_apart(s: &mut Session, edit: &str, form: &str, pairs: &[(u64, u64)], size: (f64, f64, f64)) -> Vec<String> {
    let list = run(s, "joint.list", json!({}));
    let mut out: Vec<String> = list["errors"].as_array().into_iter().flatten().map(|e| format!("{edit}: {} {}", e["name"], e["why"])).collect();
    let v = |f: &serde_json::Value, k: &str| {
        Vec3::new(f[k][0].as_f64().unwrap_or(f64::NAN), f[k][1].as_f64().unwrap_or(f64::NAN), f[k][2].as_f64().unwrap_or(f64::NAN))
    };
    let world = |o: u64, p: Vec3| solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, o), p);
    let (sa, sb) = arm_spots(form, size);
    let (sa0, _) = arm_spots(form, arm_size(&[]));
    for (kind, (a, b)) in ARM_KINDS.iter().zip(pairs) {
        let name = format!("{form}-{kind}");
        let Some(j) = list["joints"].as_array().into_iter().flatten().find(|j| j["name"] == name.as_str()) else {
            out.push(format!("{edit}: {name} is gone"));
            continue;
        };
        let (oa, ob, za, zb) = (v(&j["frame_a"], "origin"), v(&j["frame_b"], "origin"), v(&j["frame_a"], "z"), v(&j["frame_b"], "z"));
        let (at_a, at_b) = (world(*a, sa), world(*b, sb));
        let mut why = Vec::new();
        if oa.dist(at_a) > 1e-6 {
            why.push(format!("A's origin at {oa:?}, its geometry at {at_a:?}"));
        }
        match *kind {
            "as_built" => {
                // B was made 60 mm along Y from A, the origin wherever it was on A.
                let want = world(*a, Vec3::new(0.0, 60.0, 0.0) + sa - sa0);
                if world(*b, Vec3::ZERO).dist(want) > 1e-6 || oa.dist(ob) > 1e-6 {
                    why.push(format!("B at {:?}, not {want:?}", world(*b, Vec3::ZERO)));
                }
            }
            "point_on_plane" => {
                if (at_b - at_a).dot(za).abs() > 1e-6 {
                    why.push(format!("B's spot {at_b:?} is off A's plane at {at_a:?} z {za:?}"));
                }
            }
            _ => {
                if ob.dist(at_b) > 1e-6 || at_a.dist(at_b) > 1e-6 || za.dot(zb) > -1.0 + 1e-9 {
                    why.push(format!("B's origin at {ob:?} z {zb:?}, its geometry at {at_b:?}, A's at {at_a:?} z {za:?}"));
                }
            }
        }
        if !why.is_empty() {
            out.push(format!("{edit}: {name}: {}", why.join("; ")));
        }
    }
    out
}

/// The A, B arm occurrence pairs (one per joint type), A grounded, from the arm's first
/// occurrence `first` (at the origin).
pub(crate) fn arm_pairs(s: &mut Session, first: u64) -> Vec<(u64, u64)> {
    run(s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    (0..ARM_KINDS.len())
        .map(|k| {
            let y = 120.0 * k as f64;
            let a = if k == 0 {
                first
            } else {
                run(s, "occurrence.copy", json!({"occurrence": first, "translate": [0, y, 0]}))["occurrence"].as_u64().unwrap_or(0)
            };
            run(s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
            let b = run(s, "occurrence.copy", json!({"occurrence": first, "translate": [0, y + 60.0, 0]}))["occurrence"].as_u64().unwrap_or(0);
            (a, b)
        })
        .collect()
}

/// Two arms jointed top face to bottom face, the arm's thickness, holes and length changed in the
/// design: every joint re-solves onto the moved faces, edges and corners (the joint dialog kept
/// a round edge, a straight one and a corner as points where they were picked, so a thicker
/// arm overlapped the one jointed to it).
#[test]
fn jointed_arms_stay_together_as_the_arm_changes() {
    let mut apart = Vec::new();
    for form in ARM_FORMS {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Arm"}));
        arm_part(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let first = occ(&s, "Arm");
        let pairs = arm_pairs(&mut s, first);
        joint_arms(&mut s, form, &pairs);
        apart.extend(arms_apart(&mut s, "as made", form, &pairs, arm_size(&[])));
        for (i, (name, value)) in ARM_EDITS.into_iter().enumerate() {
            run(&mut s, "parameters.change", json!({"name": name, "expression": format!("{value} mm")}));
            apart.extend(arms_apart(&mut s, &format!("{name} = {value}"), form, &pairs, arm_size(&ARM_EDITS[..=i])));
        }
    }
    assert!(apart.is_empty(), "{} joints apart:\n{}", apart.len(), apart.join("\n"));
}

/// A planar face with a hole locates its joint origin outline centre from exact B-rep loops.
#[test]
fn planar_face_with_hole_locates_outline_centre_from_brep_loops() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 20], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Body"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "joint.origin", json!({"name": "CenterOrigin", "occurrence": "Plate:1", "face": [0, 0, 10]}));
    assert!(r["error"].is_null(), "{r}");
    let jo = s.doc.assembly.origins.iter().find(|o| o.name == "CenterOrigin").unwrap();
    let frame = s.doc.origin_world(&s.model.state(), &jo.origin).unwrap();
    let point = solidcraft_doc::apply_point(&frame, Vec3::ZERO);
    // The plate outline is [-50, 50] in X and Y, centered at (0, 0), so outline centre is at (0, 0, 10).
    assert!((point.x).abs() < 1e-4 && (point.y).abs() < 1e-4 && (point.z - 10.0).abs() < 1e-4, "expected (0, 0, 10), got {point:?}");
}

/// A joint origin at the centre of a flat face with a curved edge lands on the face's exact
/// centroid: the half disc on top of a half cylinder of radius 10 has its centroid 40/(3π) from
/// the diameter. Centres taken from the display mesh missed it by about 0.0087 mm here, and by a
/// share of the part's size in general (#39653).
#[test]
fn face_centre_joint_origin_is_the_exact_centroid_of_a_curved_face() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Half"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 5, "body_name": "Body"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 7, "corner": [-20, -20, -1], "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "joint.origin", json!({"name": "Centre", "occurrence": "Half:1", "face": [0, 5, 5]}));
    assert!(r["error"].is_null(), "{r}");
    let jo = s.doc.assembly.origins.iter().find(|o| o.name == "Centre").unwrap();
    let frame = s.doc.origin_world(&s.model.state(), &jo.origin).unwrap();
    let p = solidcraft_doc::apply_point(&frame, Vec3::ZERO);
    let y = 40.0 / (3.0 * std::f64::consts::PI);
    assert!(p.x.abs() < 1e-9 && (p.y - y).abs() < 1e-9 && (p.z - 5.0).abs() < 1e-9, "expected (0, {y}, 5), got {p:?}");
}

/// Plate spanning x in [PX, PX + 5], y in [0, 100], z in [0, 100] with an X-axis Ø6 through-hole
/// at (y = 50, z = 50), plus a washer component with an X-axis Ø6 bore (x in [0, 2]).
fn plate_and_washer() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "PX", "expression": "1015 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 100, "height": 100, "corner": ["PX", 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": ["PX - 5 mm", 50, 50], "axis": [1, 0, 0], "radius": 3, "height": 15, "operation": "cut"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Washer"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 0], "radius": 6, "height": 2, "body_name": "Washer"}));
    run(&mut s, "solid.cylinder", json!({"base": [-1, 0, 0], "axis": [1, 0, 0], "radius": 3, "height": 4, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// Adding a chamfer to a through-hole entry keeps an existing `insert` joint on the plate's
/// planar face instead of shifting inward to the recessed cylinder-cone rim, while still
/// following the plate face when the plate translates (#22049).
#[test]
fn insert_joint_on_hole_rim_stays_on_plate_face_after_chamfer_and_follows_plate_translation() {
    let mut s = plate_and_washer();
    let r = run(
        &mut s,
        "assembly.constraint.create",
        json!({
            "type": "insert",
            "name": "WasherSeat",
            "a": {"occurrence": "Plate", "circle": [1015, 53, 50]},
            "b": {"occurrence": "Washer", "circle": [2, 3, 0]},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(near(place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1015.0, 50.0, 50.0)));
    assert!(near(place(&s, "Washer", Vec3::new(0.0, 0.0, 0.0)), Vec3::new(1013.0, 50.0, 50.0)));

    // Add a 0.5 x 45 deg chamfer to the hole entry on the plate.
    run(&mut s, "component.activate", json!({"component": "Plate"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[1015, 53, 50]], "distance": 0.5, "body": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    let seat = place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0));
    assert!(near(seat, Vec3::new(1015.0, 50.0, 50.0)), "washer must stay on plate face x = 1015, not shift inward: {seat:?}");
    assert!(near(place(&s, "Washer", Vec3::new(0.0, 0.0, 0.0)), Vec3::new(1013.0, 50.0, 50.0)));

    let inspected = run(&mut s, "joint.inspect", json!({"joint": "WasherSeat"}));
    let oa = &inspected["joints"][0]["a"]["frame"]["origin"];
    let za = &inspected["joints"][0]["a"]["frame"]["z"];
    assert!(near(Vec3::new(oa[0].as_f64().unwrap(), oa[1].as_f64().unwrap(), oa[2].as_f64().unwrap()), Vec3::new(1015.0, 50.0, 50.0)), "{inspected}");
    assert!(near(Vec3::new(za[0].as_f64().unwrap(), za[1].as_f64().unwrap(), za[2].as_f64().unwrap()), -Vec3::X), "{inspected}");

    // Translating the plate still moves the washer with the plate face.
    run(&mut s, "parameters.change", json!({"name": "PX", "expression": "1025 mm"}));
    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    let moved = place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0));
    assert!(near(moved, Vec3::new(1025.0, 50.0, 50.0)), "washer must follow translated plate face to x = 1025: {moved:?}");

    // Chamfering the opposite end of the hole as well leaves the origin on the x = 1025 face.
    run(&mut s, "component.activate", json!({"component": "Plate"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[1030, 53, 50]], "distance": 0.5, "body": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    let both_chamfered = place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0));
    assert!(near(both_chamfered, Vec3::new(1025.0, 50.0, 50.0)), "{both_chamfered:?}");

    // Explicit `circle` (cylinder wall) + `end` (planar plate face across the chamfer) is
    // accepted by both `joint.origin` and `joint.edit`, while an unrelated side face is refused.
    let wall = face_name(&mut s, "Plate", Vec3::new(1027.5, 53.0, 50.0));
    let front = face_name(&mut s, "Plate", Vec3::new(1025.0, 10.0, 10.0));
    let side = face_name(&mut s, "Plate", Vec3::new(1027.5, 0.0, 50.0));
    assert!(!wall.is_empty() && !front.is_empty() && !side.is_empty());
    run(&mut s, "joint.origin", json!({"name": "WallOnFront", "occurrence": "Plate", "circle": wall, "end": front}));
    let (pt, z) = origin_frame(&s, "WallOnFront").unwrap();
    assert!(near(pt, Vec3::new(1025.0, 50.0, 50.0)) && near(z, -Vec3::X), "{pt:?} {z:?}");
    let edited = run(&mut s, "joint.edit", json!({"joint": "WasherSeat", "a": {"occurrence": "Plate", "circle": wall, "end": front}}));
    assert_eq!(edited["errors"], json!([]), "{edited}");
    assert!(near(place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1025.0, 50.0, 50.0)));
    assert!(s.execute("joint.origin", &json!({"name": "BadEnd", "occurrence": "Plate", "circle": wall, "end": side})).is_err());
}

/// Picking `circle` on the outer circular rim (edge or centre) of a chamfered or countersunk
/// hole succeeds and places the origin on the planar face along the cone's axis (#22049).
#[test]
fn circle_origin_accepts_chamfer_and_countersink_outer_rim() {
    let mut s = plate_and_washer();
    run(&mut s, "component.activate", json!({"component": "Plate"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[1015, 53, 50]], "distance": 0.5, "body": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Outer chamfer rim edge is at x = 1015, radius = 3.5 -> point [1015, 53.5, 50].
    let r = run(
        &mut s,
        "assembly.constraint.create",
        json!({
            "type": "insert",
            "name": "OnChamferRim",
            "a": {"occurrence": "Plate", "circle": [1015, 53.5, 50]},
            "b": {"occurrence": "Washer", "circle": [2, 3, 0]},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    let snap = origin(&s, "OnChamferRim", true);
    assert!(matches!(&snap, Snap::CircleCenter { face: Some(_), end: Some(_), .. }), "outer rim keeps cone face and planar end: {snap:?}");
    assert!(near(place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1015.0, 50.0, 50.0)));

    // joint.edit with `circle` on the chamfer outer rim also succeeds.
    let edited = run(&mut s, "joint.edit", json!({"joint": "OnChamferRim", "a": {"occurrence": "Plate", "circle": [1015, 53.5, 50]}}));
    assert_eq!(edited["errors"], json!([]), "{edited}");
    assert!(near(place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1015.0, 50.0, 50.0)));

    // Picking the chamfer outer rim by its centre (with and without z, as the UI sends) keeps a
    // persistent CircleCenter origin rather than falling back to a static Point.
    run(&mut s, "joint.origin", json!({"name": "ChamferCenter", "occurrence": "Plate", "circle": [1015, 50, 50]}));
    run(&mut s, "joint.origin", json!({"name": "ChamferCenterZ", "occurrence": "Plate", "circle": [1015, 50, 50], "z": [-1, 0, 0]}));
    for name in ["ChamferCenter", "ChamferCenterZ"] {
        let jo = s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap();
        assert!(matches!(&jo.origin.snap, Snap::CircleCenter { face: Some(_), end: Some(_), .. }), "{name}: {:?}", jo.origin.snap);
        let (pt, z) = origin_frame(&s, name).unwrap();
        assert!(near(pt, Vec3::new(1015.0, 50.0, 50.0)) && near(z, -Vec3::X), "{name}: {pt:?} {z:?}");
    }

    // Translating the plate moves all chamfer-rim origins with the plate face.
    run(&mut s, "parameters.change", json!({"name": "PX", "expression": "1030 mm"}));
    assert!(near(place(&s, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1030.0, 50.0, 50.0)));
    for name in ["ChamferCenter", "ChamferCenterZ"] {
        let (pt, z) = origin_frame(&s, name).unwrap();
        assert!(near(pt, Vec3::new(1030.0, 50.0, 50.0)) && near(z, -Vec3::X), "{name}: {pt:?} {z:?}");
    }

    // Countersunk hole outer rim (Ø10 countersink on Ø6 bore at z = 10 -> outer rim radius 5).
    let mut cs = Session::default();
    run(&mut cs, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(
        &mut cs,
        "solid.hole",
        json!({"position": [20, 20, 10], "diameter": 6, "depth": 10, "type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg"}),
    );
    run(&mut cs, "joint.origin", json!({"name": "CsRim", "occurrence": 0, "circle": [25, 20, 10]}));
    run(&mut cs, "joint.origin", json!({"name": "CsCenter", "occurrence": 0, "circle": [20, 20, 10], "z": [0, 0, 1]}));
    for name in ["CsRim", "CsCenter"] {
        let jo = cs.doc.assembly.origins.iter().find(|o| o.name == name).unwrap();
        assert!(matches!(&jo.origin.snap, Snap::CircleCenter { face: Some(_), end: Some(_), .. }), "{name}: {:?}", jo.origin.snap);
        let (pt, z) = origin_frame(&cs, name).unwrap();
        assert!(near(pt, Vec3::new(20.0, 20.0, 10.0)) && near(z, Vec3::Z), "{name}: {pt:?} {z:?}");
    }
}

/// Adding a chamfer to a linked plate part and running `component.update_links` keeps an
/// existing `insert` joint on the plate's planar face (#22049).
#[test]
fn linked_plate_chamfer_keeps_insert_joint_on_plate_face_through_update_links() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chamfer-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.solidcraft");

    let mut plate = Session::default();
    run(&mut plate, "solid.box", json!({"length": 5, "width": 100, "height": 100, "corner": [1015, 0, 0], "body_name": "Plate"}));
    run(&mut plate, "solid.cylinder", json!({"base": [1010, 50, 50], "axis": [1, 0, 0], "radius": 3, "height": 15, "operation": "cut"}));
    run(&mut plate, "file.save", json!({"path": plate_path}));

    let mut asm = Session::default();
    run(&mut asm, "component.insert_design", json!({"path": plate_path, "name": "Plate"}));
    let plate_occ = occ(&asm, "Plate");
    run(&mut asm, "occurrence.ground", json!({"occurrence": plate_occ, "grounded": true}));
    run(&mut asm, "component.create", json!({"name": "Washer"}));
    run(&mut asm, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 0], "radius": 6, "height": 2, "body_name": "Washer"}));
    run(&mut asm, "solid.cylinder", json!({"base": [-1, 0, 0], "axis": [1, 0, 0], "radius": 3, "height": 4, "operation": "cut"}));
    run(&mut asm, "component.activate", json!({"component": "root"}));

    let r = run(
        &mut asm,
        "assembly.constraint.create",
        json!({
            "type": "insert",
            "name": "WasherSeat",
            "a": {"occurrence": "Plate", "circle": [1015, 53, 50]},
            "b": {"occurrence": "Washer", "circle": [2, 3, 0]},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(near(place(&asm, "Washer", Vec3::new(2.0, 0.0, 0.0)), Vec3::new(1015.0, 50.0, 50.0)));

    run(&mut plate, "solid.chamfer", json!({"edges": [[1015, 53, 50]], "distance": 0.5, "body": "Plate"}));
    run(&mut plate, "file.save", json!({}));

    let update = run(&mut asm, "component.update_links", json!({}));
    assert_eq!(update["updated"], json!(["Plate"]), "{update}");
    let solved = run(&mut asm, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    let seat = place(&asm, "Washer", Vec3::new(2.0, 0.0, 0.0));
    assert!(near(seat, Vec3::new(1015.0, 50.0, 50.0)), "washer shifted inward after linked chamfer update: {seat:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn joint_create_and_edit_face_on_cylinder_hole_resolves_axis_on_identity_and_rotated_occurrences() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    // A plate with a vertical through-hole of radius 4.5 at (200, -100), z in [-20.0, -5.5], plus
    // an arm extending 380 mm in +Y whose +X planar face lies on x = 204.5 (coplanar with the pick
    // on the hole's +X wall, ~210 mm away) so a planar-face fallback would jump there with normal
    // (1, 0, 0).
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 14.5, "corner": [170, -120, -20.0]}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 381, "height": 14.5, "corner": [174.5, -81, -20.0], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [200, -100, -25], "axis": [0, 0, 1], "radius": 4.5, "height": 30, "operation": "cut"}));
    let plate1 = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate1, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate2 = run(&mut s, "occurrence.copy", json!({"occurrence": plate1, "translate": [0, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": plate2, "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0], "translate": [200, 0, 0]}),
    );
    run(&mut s, "occurrence.ground", json!({"occurrence": plate2, "grounded": true}));
    run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 4.5, "height": 30}));
    let pin = occ(&s, "Pin");
    run(&mut s, "component.activate", json!({"component": "root"}));

    let local_pick = Vec3::new(204.5, -100.0, -12.75);
    let hole_wall = face_name(&mut s, "Plate", local_pick);
    let pin_wall = face_name(&mut s, "Pin", Vec3::new(4.5, 0.0, 15.0));
    assert!(!hole_wall.is_empty() && !pin_wall.is_empty());

    let vec = |v: &Value| Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap());
    let assert_side_on_hole = |s: &mut Session, occ_id: u64| {
        let info = run(s, "joint.inspect", json!({"joint": "Cyl"}));
        let j = &info["joints"][0];
        assert_eq!(j["errors"], json!([]), "{info}");
        assert_eq!(j["conflicts"], json!([]), "{info}");
        let side = &j["a"];
        assert_eq!(side["occurrence"].as_u64(), Some(occ_id), "{side}");
        assert_eq!(side["resolves"], json!(true), "{side}");
        assert_eq!(side["snap"]["type"], json!("circle_center"), "{side}");
        assert_eq!(side["snap"]["face"].as_str(), Some(hole_wall.as_str()), "{side}");
        assert!(side["snap"]["end"].as_str().is_some_and(|e| !e.is_empty()), "{side}");
        let t = solidcraft_doc::joints::occurrence_world(&s.doc, occ_id);
        let axis_dir = solidcraft_doc::apply_vector(&t, Vec3::Z).normalized().unwrap();
        let axis_lo = solidcraft_doc::apply_point(&t, Vec3::new(200.0, -100.0, -20.0));
        let axis_hi = solidcraft_doc::apply_point(&t, Vec3::new(200.0, -100.0, -5.5));
        let origin = vec(&side["frame"]["origin"]);
        let z = vec(&side["frame"]["z"]);
        let rel = origin - axis_lo;
        let along = rel.dot(axis_dir);
        let radial = (rel - axis_dir * along).len();
        let span = (axis_hi - axis_lo).dot(axis_dir);
        assert!(radial < 1e-6, "origin {origin:?} is {radial} mm off cylinder axis ({axis_lo:?}..{axis_hi:?})");
        assert!(along >= -1e-6 && along <= span + 1e-6, "origin {origin:?} outside axial span [0, {span}]: {along}");
        assert!(z.dot(axis_dir).abs() > 1.0 - 1e-9, "z {z:?} not parallel to cylinder axis {axis_dir:?}");
    };

    // 1. joint.create with `face: [x, y, z]` on cylindrical walls (identity occurrence).
    let r = run(
        &mut s,
        "joint.create",
        json!({
            "type": "cylindrical",
            "name": "Cyl",
            "a": {"occurrence": plate1, "face": [local_pick.x, local_pick.y, local_pick.z]},
            "b": {"occurrence": pin, "face": [4.5, 0.0, 15.0]}
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_side_on_hole(&mut s, plate1);
    let inspected = run(&mut s, "joint.inspect", json!({"joint": "Cyl"}));
    assert_eq!(inspected["joints"][0]["b"]["snap"]["type"], json!("circle_center"), "{inspected}");
    assert_eq!(inspected["joints"][0]["b"]["snap"]["face"].as_str(), Some(pin_wall.as_str()), "{inspected}");

    // 2. joint.edit onto the 180-degree-rotated second occurrence via `face: [x, y, z]`.
    let t2 = solidcraft_doc::joints::occurrence_world(&s.doc, plate2);
    let pick2 = solidcraft_doc::apply_point(&t2, local_pick);
    let r = run(&mut s, "joint.edit", json!({"joint": "Cyl", "a": {"occurrence": plate2, "face": [pick2.x, pick2.y, pick2.z]}}));
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_side_on_hole(&mut s, plate2);

    // 3. joint.edit with `face: "<cylinder_face_name>"` on both occurrences.
    for occ_id in [plate1, plate2] {
        let r = run(&mut s, "joint.edit", json!({"joint": "Cyl", "a": {"occurrence": occ_id, "face": hole_wall}}));
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_side_on_hole(&mut s, occ_id);
    }

    // 4. joint.edit with `face: [x, y, z]` on a planar face still produces `face_center` with its plane normal.
    let r = run(&mut s, "joint.edit", json!({"joint": "Cyl", "a": {"occurrence": plate1, "face": [185.0, -100.0, -5.5]}}));
    assert_eq!(r["errors"], json!([]), "{r}");
    let info = run(&mut s, "joint.inspect", json!({"joint": "Cyl"}));
    assert_eq!(info["joints"][0]["a"]["snap"]["type"], json!("face_center"), "{info}");
    assert!(near(vec(&info["joints"][0]["a"]["frame"]["z"]), Vec3::Z), "{info}");

    // 5. Legacy saved `Snap::FaceCenter` naming a cylinder resolves to the cylinder axis, not the distant plane.
    let legacy = solidcraft_doc::joints::JointOrigin::new(
        plate1,
        Snap::FaceCenter { pick: local_pick, face: Some(hole_wall.clone()), x: None, mesh_centre: false },
    );
    let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &legacy).unwrap();
    let legacy_origin = Vec3::new(m[3][0], m[3][1], m[3][2]);
    let legacy_z = Vec3::new(m[2][0], m[2][1], m[2][2]);
    assert!(
        (legacy_origin.x - 200.0).abs() < 1e-6
            && (legacy_origin.y + 100.0).abs() < 1e-6
            && legacy_origin.z >= -20.0 - 1e-6
            && legacy_origin.z <= -5.5 + 1e-6,
        "legacy origin {legacy_origin:?} off hole axis"
    );
    assert!(legacy_z.dot(Vec3::Z).abs() > 1.0 - 1e-9, "legacy z {legacy_z:?}");

    // 6. A non-planar, non-round face (sphere) given as `face` is refused rather than jumping to a plane.
    run(&mut s, "component.create", json!({"name": "Orb"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.sphere", json!({"center": [10, 10, 20], "radius": 8, "operation": "new", "body_name": "Ball"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let err = s
        .execute("joint.origin", &json!({"occurrence": "Orb", "face": [18, 10, 20], "name": "OnBall"}))
        .expect_err("sphere face must not silently snap to box plane")
        .to_string();
    assert!(err.contains("not planar or round"), "{err}");
}

/// A slot cut along a round boss, through the spot a joint was picked at, leaves two pieces of
/// one cylinder: the joint stays on its axis and at its end. A groove round the boss leaves pieces at
/// two heights, and the joint says its face is gone instead of taking one of them (#40905).
#[test]
fn a_joint_on_a_round_wall_stays_when_a_slot_takes_the_spot_picked() {
    let jointed = || {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 20, "base": [30, 20, 10], "operation": "join"}));
        run(&mut s, "component.create", json!({"name": "Ring", "grounded": false}));
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [200, 0, 0], "operation": "new", "body_name": "RingBody"}));
        run(
            &mut s,
            "joint.create",
            json!({"type": "cylindrical", "name": "J", "a": {"occurrence": "Base:1", "face": [38, 20, 20]}, "b": {"occurrence": "Ring:1", "face": [208, 0, 15]}}),
        );
        run(&mut s, "component.activate", json!({"component": "Base"}));
        s
    };
    let mut s = jointed();
    let before = run(&mut s, "joint.list", json!({}));
    assert_eq!(before["errors"], json!([]), "before the slot: {before}");
    run(&mut s, "solid.box", json!({"length": 30, "width": 4, "height": 30, "corner": [30, 18, 10], "operation": "cut"}));
    let after = run(&mut s, "joint.list", json!({}));
    assert_eq!(after["errors"], json!([]), "after the slot: {after}");
    for part in ["origin", "z"] {
        let v = |list: &Value| {
            let at = |i: usize| list["joints"][0]["frame_a"][part][i].as_f64().unwrap();
            Vec3::new(at(0), at(1), at(2))
        };
        assert!(near(v(&before), v(&after)), "the joint's {part} moved: {before} -> {after}");
    }

    let mut s = jointed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 18, "name": "Groove"}));
    for radius in [7, 12] {
        run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": radius}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Groove", "distance": 4, "operation": "cut"}));
    let grooved = run(&mut s, "joint.list", json!({}));
    assert_eq!(grooved["errors"].as_array().map(Vec::len), Some(1), "after the groove: {grooved}");
}

/// A 20 mm slot between two walls (inner faces x = 10 and x = 30) in a grounded Slot component.
fn slot() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Slot"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let slot = occ(&s, "Slot");
    run(&mut s, "occurrence.ground", json!({"occurrence": slot, "grounded": true}));
    s
}

/// [`slot`] plus a 12 mm slider, symmetric about its own YZ, in a Slider component.
fn slot_and_slider() -> Session {
    let mut s = slot();
    run(&mut s, "component.create", json!({"name": "Slider"}));
    run(&mut s, "solid.box", json!({"length": 12, "width": 8, "height": 6, "corner": [-6, -4, 2]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// The Center rule between the slot's walls and the slider's own YZ datum.
fn center() -> Value {
    json!({
        "type": "center",
        "a": {"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5]]},
        "b": {"occurrence": "Slider:1", "plane": "YZ"},
    })
}

/// The Center rule places the slider midway between the slot's walls (4 mm either side in a
/// 20 mm slot holding a 12 mm slider) and leaves it free to slide along them (#6061).
#[test]
fn center_rule_places_a_slider_midway_between_slot_walls() {
    let mut s = slot_and_slider();
    let r = run(&mut s, "assembly.constraint.create", center());
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["name"], json!("Center1"));
    assert!(near(place(&s, "Slider", Vec3::new(6.0, 0.0, 0.0)), Vec3::new(26.0, 0.0, 0.0)));
    assert!(near(place(&s, "Slider", Vec3::new(-6.0, 0.0, 0.0)), Vec3::new(14.0, 0.0, 0.0)));
    // The rule holds the midpoint only: the slider keeps the planar pair's three freedoms.
    let dof = r["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == json!(occ(&s, "Slider")));
    assert_eq!(dof.unwrap()["dof"], json!(3), "{r}");
    // Saved as an ordinary planar joint tagged with the rule.
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["joints"][0]["constraint"], json!("center"), "{listed}");
    let inspected = run(&mut s, "joint.inspect", json!({}));
    let schema = serde_json::to_value(crate::schema::output_schema_for::<crate::schema::joints::InspectJointResult>()).unwrap();
    assert!(crate::schema::tests::conforms(&schema, &schema, &inspected), "{inspected}");
    assert_eq!(inspected["joints"][0]["a"]["references"].as_array().map(Vec::len), Some(2));
}

/// Wall order cannot change a centered slider's orientation or signed gap.
#[test]
fn center_rule_keeps_the_same_pose_when_the_wall_order_is_reversed() {
    for flip in [false, true] {
        let mut pose = None;
        for reverse in [false, true] {
            let mut s = slot_and_slider();
            let mut p = center();
            p["offset"] = json!(2);
            p["flip"] = json!(flip);
            if reverse {
                p["a"]["faces"].as_array_mut().unwrap().reverse();
            }
            let r = run(&mut s, "assembly.constraint.create", p);
            assert_eq!(r["errors"], json!([]), "{r}");
            let at = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z].map(|p| place(&s, "Slider", p));
            assert!(((at[0].x - 20.0).abs() - 2.0).abs() < 1e-6);
            if !flip {
                for (i, dir) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
                    assert!(near(at[i + 1] - at[0], dir), "{at:?}");
                }
            }
            if let Some(first) = pose.replace(at) {
                assert!(at.into_iter().zip(first).all(|(a, b)| near(a, b)), "{at:?} != {first:?}");
            }
        }
    }
}

/// A wall that moves re-centers the slider: the between-faces reference follows the face by name.
#[test]
fn center_rule_recenters_when_a_wall_moves() {
    let mut s = slot_and_slider();
    run(&mut s, "assembly.constraint.create", center());
    // The slot widens to 25: the second wall moves from x = 30 to x = 35.
    let wall = s.doc.find_feature("Box2").map(|f| f.id).unwrap();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": wall, "command": "solid.box", "params": {"length": 5, "width": 20, "height": 10, "corner": [35, 0, 0]}}),
    );
    assert!(near(place(&s, "Slider", Vec3::new(6.0, 0.0, 0.0)), Vec3::new(28.5, 0.0, 0.0)));
    assert!(near(place(&s, "Slider", Vec3::new(-6.0, 0.0, 0.0)), Vec3::new(16.5, 0.0, 0.0)));
}

/// The whole slot moving carries the centered slider with it.
#[test]
fn center_rule_follows_the_whole_part_moving() {
    let mut s = slot_and_slider();
    run(&mut s, "assembly.constraint.create", center());
    let slot = occ(&s, "Slot");
    run(&mut s, "occurrence.move", json!({"occurrence": slot, "translate": [5, 0, 0], "move_grounded": true}));
    assert!(near(place(&s, "Slider", Vec3::new(6.0, 0.0, 0.0)), Vec3::new(31.0, 0.0, 0.0)));
    assert!(near(place(&s, "Slider", Vec3::new(-6.0, 0.0, 0.0)), Vec3::new(19.0, 0.0, 0.0)));
}

/// A round part centers by its axis: the between-faces reference in a line-on-plane relation,
/// the three-face form (two walls and the pin's one round face).
#[test]
fn center_rule_centers_a_round_part_by_its_axis() {
    let mut s = slot();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [100, 10, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(
        &mut s,
        "joint.create",
        json!({
            "type": "line_on_plane",
            "a": {"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5]]},
            "b": {"occurrence": "Pin:1", "circle": [103, 10, 5]},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(near(place(&s, "Pin", Vec3::new(100.0, 10.0, 5.0)), Vec3::new(20.0, 10.0, 5.0)));
}

/// Between two faces on a plain cylinder's two ends puts the origin on its axis, halfway along,
/// wherever on the ends the picks land; a slot's walls keep the picks' midpoint (#29653).
#[test]
fn between_faces_on_a_cylinders_ends_sits_on_its_axis() {
    let mut s = slot();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let frame = |s: &Session, p: Value| {
        let origin = s.joint_origin_for_alignment(&p).expect("origin");
        (origin.snap.clone(), s.doc.origin_world(&s.model.state(), &origin).expect("frame"))
    };
    let at = |s: &Session, p: Value| {
        let (snap, m) = frame(s, p);
        (snap, Vec3::new(m[3][0], m[3][1], m[3][2]), m[2][2].abs())
    };
    let (snap, origin, z) = at(&s, json!({"occurrence": "Pin:1", "faces": [[103, 1, 0], [98, -4, 20]]}));
    assert!(matches!(snap, Snap::BetweenFaces { snap: Some(_), .. }), "{snap:?}");
    assert!(near(origin, Vec3::new(100.0, 0.0, 10.0)), "{origin:?}");
    assert!((z - 1.0).abs() < 1e-9, "z along the axis: {z}");
    // The other pick order gives the very same frame, turn about the axis included.
    let (_, forward) = frame(&s, json!({"occurrence": "Pin:1", "faces": [[103, 1, 0], [98, -4, 20]]}));
    let (_, reversed) = frame(&s, json!({"occurrence": "Pin:1", "faces": [[98, -4, 20], [103, 1, 0]]}));
    for (f, r) in forward.iter().flatten().zip(reversed.iter().flatten()) {
        assert!((f - r).abs() < 1e-9, "{forward:?} != {reversed:?}");
    }
    let (snap, origin, _) = at(&s, json!({"occurrence": "Slot:1", "faces": [[10, 4, 2], [30, 8, 6]]}));
    assert!(matches!(snap, Snap::BetweenFaces { snap: None, .. }), "{snap:?}");
    assert!(near(origin, Vec3::new(20.0, 6.0, 4.0)), "{origin:?}");
}

/// Between two faces on the two flat ends of an extruded profile that is not round puts the
/// origin at their centre, halfway along, wherever on the ends the picks land (#32214); a plate's
/// two faces around a hole keep the picks' midpoint.
#[test]
fn between_faces_on_a_prisms_ends_sits_at_their_centre() {
    let mut s = slot();
    run(&mut s, "component.create", json!({"name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    // A D: three lines and a half circle, 40 long and 20 wide with the round end at x = 240.
    run(&mut s, "sketch.line", json!({"points": [[240, 20], [200, 20], [200, 0], [240, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [240, 10], "start": [240, 0], "end": [240, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let frame = |s: &Session, p: Value| {
        let origin = s.joint_origin_for_alignment(&p).expect("origin");
        (origin.snap.clone(), s.doc.origin_world(&s.model.state(), &origin).expect("frame"))
    };
    // The centre a face-centre pick on the D's end gives, halfway up the extrusion.
    let (_, centre) = frame(&s, json!({"occurrence": "Bar:1", "face": [205, 3, 0]}));
    let centre = Vec3::new(centre[3][0], centre[3][1], 5.0);
    assert!(centre.x > 221.0 && near(Vec3::new(0.0, centre.y, 0.0), Vec3::new(0.0, 10.0, 0.0)), "{centre:?}");
    let picks = [json!([205, 3, 0]), json!([245, 15, 10])];
    let (snap, forward) = frame(&s, json!({"occurrence": "Bar:1", "faces": [picks[0], picks[1]]}));
    assert!(matches!(snap, Snap::BetweenFaces { snap: Some(_), .. }), "{snap:?}");
    let origin = Vec3::new(forward[3][0], forward[3][1], forward[3][2]);
    assert!(near(origin, centre), "{origin:?}, the ends' centre {centre:?}");
    assert!((forward[2][2].abs() - 1.0).abs() < 1e-9, "z along the extrusion: {forward:?}");
    let (_, reversed) = frame(&s, json!({"occurrence": "Bar:1", "faces": [picks[1], picks[0]]}));
    for (f, r) in forward.iter().flatten().zip(reversed.iter().flatten()) {
        assert!((f - r).abs() < 1e-9, "{forward:?} != {reversed:?}");
    }

    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4, "corner": [300, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": [310, 10, 4], "direction": [0, 0, -1], "diameter": 4, "depth": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (snap, m) = frame(&s, json!({"occurrence": "Plate:1", "faces": [[312, 12, 0], [316, 12, 4]]}));
    assert!(matches!(snap, Snap::BetweenFaces { snap: None, .. }), "{snap:?}");
    assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(314.0, 12.0, 2.0)), "{m:?}");
}

/// A long prism whose far end leans 8e-10 rad off parallel to the near one, as an imported
/// part's can, still offers its ends' centre: recognising the ends keeps the angular window it
/// had. Center itself takes the walls as parallel within 1e-9 (`construct::midway`), but over
/// the bar's 50 m that lean moves the far end 4e-5 mm, past the 1e-5 length tolerance the
/// kernel now pairs a flat wall by, so the ends were no longer recognised.
#[test]
fn between_faces_on_a_slightly_leaning_prisms_ends_sits_at_their_centre() {
    let mut s = slot();
    run(&mut s, "component.create", json!({"name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    // 1000 wide: the far end runs 1000 * 8e-10 = 8e-7 further out at its top.
    let lean = 1000.0 * 8e-10;
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50000, 0], [50000.0 + lean, 1000], [0, 1000]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let origin =
        s.joint_origin_for_alignment(&json!({"occurrence": "Bar:1", "faces": [[0, 500, 5], [50000.0 + lean / 2.0, 500, 5]]})).expect("origin");
    assert!(matches!(origin.snap, Snap::BetweenFaces { snap: Some(_), .. }), "{:?}", origin.snap);
}

/// What the rule does not take is refused, with the design left as it was.
#[test]
fn center_rule_refuses_what_it_does_not_take() {
    let mut s = slot_and_slider();
    let before = s.doc.clone();
    for (a, message) in [
        (json!({"occurrence": "Slot:1", "face": [10, 10, 5]}), "between-faces reference"),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [-6, 0, 5]]}), "two faces of one part"),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [10, 10, 8]]}), "two different faces"),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [5, 10, 10]]}), "two parallel faces"),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5], [50, 10, 5]]}), "two points"),
    ] {
        let p = json!({"type": "center", "a": a, "b": {"occurrence": "Slider:1", "plane": "YZ"}});
        let e = s.execute("assembly.constraint.create", &p).expect_err("refused").to_string();
        assert!(e.contains(message), "{}: {e}", p["a"]);
        assert_eq!(s.doc, before, "a refusal changed the design: {p}");
    }
}

#[test]
fn center_rule_cannot_lose_its_face_pair_through_joint_edit() {
    let mut s = slot_and_slider();
    let r = run(&mut s, "assembly.constraint.create", center());
    let before = s.doc.clone();
    let e = s
        .execute("joint.edit", &json!({"joint": r["joint"], "a": {"occurrence": "Slot:1", "plane": "YZ"}}))
        .expect_err("Center must keep at least one pair of faces");
    assert!(e.to_string().contains("between-faces reference"), "{e}");
    assert_eq!(s.doc, before);
}

/// One undo takes the rule back, and the saved rule reopens and re-solves.
#[test]
fn center_rule_is_one_undo_step_and_reopens() {
    let mut s = slot_and_slider();
    run(&mut s, "assembly.constraint.create", center());
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let solved = run(&mut reopened, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    assert!(near(place(&reopened, "Slider", Vec3::new(6.0, 0.0, 0.0)), Vec3::new(26.0, 0.0, 0.0)));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.joints.len(), 0);
}

/// #22615: A between-two-faces midplane origin with a circle snap centers an asymmetric shaft
/// through clevis holes via a Revolute joint without manual offset math, re-centers automatically
/// when wall spacing or hole position changes parametrically, and survives cold reopen.
#[test]
fn midplane_origin_with_hole_snap_centers_asymmetric_shaft_and_follows_edits() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "HX", "expression": "14 mm"}));
    run(&mut s, "parameters.change", json!({"name": "HY", "expression": "18 mm"}));
    // Clevis with two parallel horizontal ear plates (inner faces z = 5 and z = 25 -> midplane z = 15)
    // and an off-center hole through the lower ear at (HX, HY).
    run(&mut s, "component.create", json!({"name": "Clevis"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "LowerEar"}));
    run(&mut s, "solid.hole", json!({"position": ["HX", "HY", 5], "diameter": 8}));
    let upper = run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 25], "body_name": "UpperEar"}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let clevis = occ(&s, "Clevis");
    run(&mut s, "occurrence.ground", json!({"occurrence": clevis, "grounded": true}));

    // Asymmetric shaft extending 10 mm below its lower shoulder (z = 0) and 34 mm above its upper
    // shoulder (z = 16): shoulder midpoint is z = 8, NOT the shaft's overall midpoint (z = 20).
    run(&mut s, "component.create", json!({"name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -10], "radius": 4, "height": 60, "body_name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 16, "width": 16, "height": 16, "corner": [-8, -8, 0], "operation": "join", "participants": ["Pin"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Named midplane origin on Clevis: faces at z = 5 and z = 25, snapped to the hole cylinder wall.
    let made = run(
        &mut s,
        "joint.origin",
        json!({
            "name": "ClevisMid",
            "occurrence": "Clevis:1",
            "faces": [[2, 2, 5], [2, 2, 25]],
            "snap": {"circle": [18, 18, 2.5]},
        }),
    );
    assert_eq!(made["origin"], json!("ClevisMid"));

    // Revolute joint between ClevisMid and an inline between-faces+snap origin on Shaft's shoulders.
    let r = run(
        &mut s,
        "joint.create",
        json!({
            "name": "PinHinge",
            "type": "revolute",
            "a": "ClevisMid",
            "b": {
                "occurrence": "Shaft:1",
                "faces": [[6, 0, 0], [6, 0, 16]],
                "snap": {"circle": [4, 0, -5]},
            },
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");

    // Shoulder midpoint (0, 0, 8) lands at (14, 18, 15) — dead center between z = 5 and z = 25 and
    // coaxial with the hole, while the shaft extends asymmetrically past both ears.
    assert!(near(place(&s, "Shaft", Vec3::new(0.0, 0.0, 8.0)), Vec3::new(14.0, 18.0, 15.0)));
    let lo_z = place(&s, "Shaft", Vec3::new(0.0, 0.0, 0.0)).z;
    let hi_z = place(&s, "Shaft", Vec3::new(0.0, 0.0, 16.0)).z;
    assert!(((lo_z.min(hi_z) - 5.0) - (25.0 - lo_z.max(hi_z))).abs() < 1e-6, "equal clearance: {lo_z}..{hi_z}");

    // `joint.inspect` conforms to its output schema and lists both boundary faces + inner snap refs.
    let inspected = run(&mut s, "joint.inspect", json!({"joint": "PinHinge"}));
    let schema = serde_json::to_value(crate::schema::output_schema_for::<crate::schema::joints::InspectJointResult>()).unwrap();
    assert!(crate::schema::tests::conforms(&schema, &schema, &inspected), "{inspected}");
    assert_eq!(inspected["joints"][0]["a"]["snap"]["type"], json!("between_faces"));
    assert!(inspected["joints"][0]["a"]["snap"]["snap"].is_object(), "{inspected}");
    assert!(inspected["joints"][0]["a"]["references"].as_array().unwrap().len() >= 3, "{inspected}");

    // Parametric edits: widen clevis gap (upper ear z = 25 -> z = 35, midplane z = 20) and move hole.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": upper, "command": "solid.box", "params": {"length": 40, "width": 40, "height": 5, "corner": [0, 0, 35], "body_name": "UpperEar"}}),
    );
    run(&mut s, "parameters.change", json!({"name": "HX", "expression": "22 mm"}));
    run(&mut s, "parameters.change", json!({"name": "HY", "expression": "26 mm"}));
    assert!(near(place(&s, "Shaft", Vec3::new(0.0, 0.0, 8.0)), Vec3::new(22.0, 26.0, 20.0)));

    // Cold reopen preserves the midplane + snap origin and resolves identically.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let solved = run(&mut reopened, "joint.solve", json!({}));
    assert_eq!(solved["errors"], json!([]), "{solved}");
    assert!(near(place(&reopened, "Shaft", Vec3::new(0.0, 0.0, 8.0)), Vec3::new(22.0, 26.0, 20.0)));
}

/// #22615: Reversing the face order leaves the resolved midplane+snap frame unchanged, and `snap`
/// accepts face centers, sketch points, explicit points and named origins on the same occurrence.
#[test]
fn midplane_origin_with_snap_is_order_independent_and_supports_face_and_sketch_snaps() {
    let mut s = slot();
    run(&mut s, "component.activate", json!({"component": "Slot"}));
    run(&mut s, "sketch.create", json!({"name": "RefSk", "plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 14], "radius": 2, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sk_id = s.doc.find_feature("RefSk").unwrap().id;

    // Reverse face order with a face-center snap -> identical world frame.
    let make = |s: &mut Session, name: &str, rev: bool| {
        let mut faces = vec![json!([10, 2, 2]), json!([30, 2, 2])];
        if rev {
            faces.reverse();
        }
        run(s, "joint.origin", json!({"name": name, "occurrence": "Slot:1", "faces": faces, "snap": {"face": [5, 10, 10]}}));
        let o = s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap().origin.clone();
        s.doc.origin_world(&s.model.state(), &o).unwrap()
    };
    let f1 = make(&mut s, "Fwd", false);
    let f2 = make(&mut s, "Rev", true);
    for col in 0..4 {
        for row in 0..4 {
            assert!((f1[col][row] - f2[col][row]).abs() < 1e-9, "f1={f1:?} f2={f2:?}");
        }
    }
    // Top face of left wall has centroid (5, 10, 10) -> projected onto midplane x = 20 gives (20, 10, 10).
    assert!(near(Vec3::new(f1[3][0], f1[3][1], f1[3][2]), Vec3::new(20.0, 10.0, 10.0)));

    // Sketch-point snap projected onto midplane x = 20 -> (20, 14, 0), and follows sketch edits.
    run(
        &mut s,
        "joint.origin",
        json!({"name": "SkMid", "occurrence": "Slot:1", "faces": [[10, 2, 2], [30, 2, 2]], "snap": {"sketch": sk_id, "point": "c1.center"}}),
    );
    let sk_origin = s.doc.assembly.origins.iter().find(|o| o.name == "SkMid").unwrap().origin.clone();
    let m = s.doc.origin_world(&s.model.state(), &sk_origin).unwrap();
    assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(20.0, 14.0, 0.0)));

    // Named origin on the same occurrence used as `snap`.
    run(&mut s, "joint.origin", json!({"name": "PtRef", "occurrence": "Slot:1", "point": [0, 7, 3]}));
    run(&mut s, "joint.origin", json!({"name": "NamedMid", "occurrence": "Slot:1", "faces": [[10, 2, 2], [30, 2, 2]], "snap": "PtRef"}));
    let named_o = s.doc.assembly.origins.iter().find(|o| o.name == "NamedMid").unwrap().origin.clone();
    let nm = s.doc.origin_world(&s.model.state(), &named_o).unwrap();
    assert!(near(Vec3::new(nm[3][0], nm[3][1], nm[3][2]), Vec3::new(20.0, 7.0, 3.0)));
}

/// #22615: Invalid between-faces + snap combinations are cleanly refused, and a deleted boundary
/// face reports a joint solve error instead of silently attaching elsewhere.
#[test]
fn midplane_origin_with_snap_refuses_invalid_inputs_and_reports_missing_face() {
    let mut s = slot_and_slider();
    let before = s.doc.clone();
    for (origin, msg) in [
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5]], "snap": {"faces": [[10, 10, 5], [30, 10, 5]]}}), "cannot nest"),
        (json!({"occurrence": "Slot:1", "face": [10, 10, 5], "snap": {"point": [10, 10, 5]}}), "only valid with `faces`"),
        (
            json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5]], "snap": {"occurrence": "Slider:1", "point": [0, 0, 0]}}),
            "same occurrence",
        ),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [5, 10, 10]], "snap": {"point": [10, 10, 5]}}), "two parallel faces"),
        (json!({"occurrence": "Slot:1", "faces": [[10, 10, 5], [10, 10, 8]], "snap": {"point": [10, 10, 5]}}), "two different faces"),
    ] {
        let e = s.execute("joint.origin", &origin).expect_err("refused").to_string();
        assert!(e.contains(msg), "{origin}: {e}");
        assert_eq!(s.doc, before, "refusal mutated doc: {origin}");
    }

    // Create a valid midplane+snap joint, then delete one of the boundary wall bodies -> clean error.
    let j = run(
        &mut s,
        "joint.create",
        json!({
            "name": "CenterRigid",
            "type": "rigid",
            "a": {"occurrence": "Slot:1", "faces": [[10, 10, 5], [30, 10, 5]], "snap": {"face": [5, 10, 10]}},
            "b": {"occurrence": "Slider:1", "face": [0, 0, 8]},
        }),
    );
    assert_eq!(j["errors"], json!([]), "{j}");
    let wall2 = s.doc.find_feature("Box2").unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": wall2, "suppressed": true}));
    let solved = run(&mut s, "joint.solve", json!({}));
    let errs = solved["errors"].as_array().unwrap();
    assert_eq!(errs.len(), 1, "{solved}");
    assert!(errs[0]["why"].as_str().unwrap().contains("no longer exists"), "{solved}");
}

/// A `circle` picked on a hole's rim or wall with a `z` is the centre of that end of the hole,
/// kept by the wall's name so it follows the hole, as it is without `z`: `z` only says which way
/// the frame points. It was kept as a point at the pick, on the rim, with no warning.
#[test]
fn a_circle_picked_on_the_rim_with_z_is_the_holes_centre_and_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "HX", "expression": "30 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 100, "base": ["HX", 20, -50], "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 20, "base": [100, 20, 0], "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (plate, pin) = (occ(&s, "Plate"), occ(&s, "Pin"));
    // The top rim, the wall nearer the top, and the top centre (as the joint dialog sends it).
    for (name, pick) in [("Rim", [35, 20, 10]), ("Wall", [30, 25, 6]), ("Centre", [30, 20, 10])] {
        run(&mut s, "joint.origin", json!({"occurrence": plate, "circle": pick, "z": [0, 0, 1], "name": name}));
    }
    // joint.edit reads a side the same way.
    let pin_end = json!({"occurrence": pin, "circle": [100, 20, 0], "z": [0, 0, -1]});
    let r = run(&mut s, "joint.create", json!({"type": "rigid", "name": "Seat", "a": {"occurrence": plate, "face": [5, 5, 10]}, "b": pin_end}));
    assert_eq!(r["errors"], json!([]), "{r}");
    let r = run(&mut s, "joint.edit", json!({"joint": "Seat", "a": {"occurrence": plate, "circle": [35, 20, 10], "z": [0, 0, 1]}}));
    assert_eq!(r["errors"], json!([]), "{r}");
    for hx in [30.0, 22.0] {
        run(&mut s, "parameters.change", json!({"name": "HX", "expression": format!("{hx} mm")}));
        let named = |n: &'static str| s.doc.assembly.origins.iter().find(|o| o.name == n).map(|o| (n, o.origin.clone()));
        let seat = s.doc.assembly.joints.iter().find(|j| j.name == "Seat").map(|j| ("Seat", j.a.clone()));
        for (name, o) in [named("Rim"), named("Wall"), named("Centre"), seat].into_iter().flatten() {
            assert!(matches!(o.snap, Snap::CircleCenter { face: Some(_), .. }), "HX {hx}, {name}: kept by the hole's wall: {:?}", o.snap);
            let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o).unwrap();
            let (at, z) = (solidcraft_doc::apply_point(&m, Vec3::ZERO), solidcraft_doc::apply_vector(&m, Vec3::Z));
            assert!(near(at, Vec3::new(hx, 20.0, 10.0)) && near(z, Vec3::Z), "HX {hx}, {name}: {at:?} {z:?}");
        }
        assert!(near(place(&s, "Pin", Vec3::new(100.0, 20.0, 0.0)), Vec3::new(hx, 20.0, 10.0)), "HX {hx}: the pin sits on the hole");
    }
}

/// A plate grounded in the design and a block mated to the plate's top face.
fn mated_plate_and_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let mate = json!({"type": "mate", "a": {"occurrence": "Plate", "face": [5, 5, 10]}, "b": {"occurrence": "Block", "face": [31, 41, 50]}});
    run(&mut s, "assembly.constraint.create", mate);
    s
}

/// Deleting the feature that made a face a mate holds leaves the mate in the design, unable to
/// solve. `timeline.delete` and `selection.delete` (also as a dry run) name it, as they name the
/// features left failing; a delete that breaks no mate says nothing about mates.
#[test]
fn deleting_the_feature_behind_a_mates_face_names_the_mate_left_failing() {
    let mut s = mated_plate_and_block();
    let plate_box = s.doc.find_feature("Box1").unwrap().id;
    let block_box = s.doc.find_feature("Box2").unwrap().id;
    let name = |r: &Value, key: &str| r[key].as_array().map(|a| a.iter().map(|j| j["name"].as_str().unwrap().to_string()).collect::<Vec<_>>());

    let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": plate_box}], "dry_run": true}));
    assert_eq!(dry["would_fail_joints"], json!(["Mate1"]), "{dry}");
    let done = run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": plate_box}]}));
    assert_eq!(done["would_fail_joints"], json!(["Mate1"]), "{done}");
    run(&mut s, "edit.undo", json!({}));

    let r = run(&mut s, "timeline.delete", json!({"feature": plate_box}));
    assert_eq!(name(&r, "failing_joints"), Some(vec!["Mate1".to_string()]), "{r}");
    assert!(r["failing_joints"][0]["why"].as_str().is_some_and(|w| w.contains("no longer exists")), "{r}");
    // The reply says what `joint.solve` says, and the mate is still there.
    let solved = run(&mut s, "joint.solve", json!({"quiet": true}));
    assert_eq!(solved["errors"][0]["name"], "Mate1", "{solved}");
    assert_eq!(s.doc.assembly.joints.len(), 1);
    // A mate that already failed is not named again by the next delete.
    let again = run(&mut s, "timeline.delete", json!({"feature": block_box}));
    assert!(again.get("failing_joints").is_none(), "{again}");
}

/// A delete that leaves every mate working names none.
#[test]
fn a_delete_that_breaks_no_mate_names_none() {
    let mut s = mated_plate_and_block();
    run(&mut s, "component.activate", json!({"component": "Block"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 200, 200], "operation": "new", "body_name": "Spare"}));
    let spare = s.doc.find_feature("Box3").unwrap().id;
    let r = run(&mut s, "timeline.delete", json!({"feature": spare}));
    assert!(r.get("failing_joints").is_none(), "{r}");
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": spare}]}));
    assert!(r.get("would_fail_joints").is_none(), "{r}");
}

/// The Pin of #43993, joined to the last of four holes a pattern makes in a grounded Plate; and the
/// pattern's id and the joint's.
fn pin_in_the_last_hole() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "diameter": 8, "name": "Hole"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "name": "Row"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 30, "base": [200, 0, 0], "operation": "new", "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (plate, pin) = (occ(&s, "Plate"), occ(&s, "Pin"));
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let (a, b) = (json!({"occurrence": plate, "circle": [84, 20, 10]}), json!({"occurrence": pin, "circle": [204, 0, 0]}));
    let r = run(&mut s, "joint.create", json!({"type": "revolute", "name": "PinInHole", "a": a, "b": b}));
    assert_eq!(r["errors"], json!([]), "{r}");
    let (row, joint) = (s.doc.find_feature("Row").unwrap().id, s.doc.assembly.joints[0].id);
    (s, row, joint)
}

/// #43993: an edit, a redefine and a suppress that take away the hole a joint holds name the joint, with
/// what `joint.solve` says of it, as a delete does. A joint that failed already is not named again, also in
/// the design opened anew, and one that solves again is no news.
#[test]
fn a_change_that_takes_away_what_a_joint_holds_names_the_joint() {
    let (mut s, row, joint) = pin_in_the_last_hole();
    let three = json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
    for (command, params) in [
        ("timeline.edit", json!({"feature": row, "set": {"pattern.count1": "3"}})),
        ("timeline.redefine", json!({"feature": row, "command": "solid.pattern.rectangular", "params": three})),
        ("timeline.suppress", json!({"feature": row, "suppressed": true})),
        ("timeline.delete", json!({"feature": row})),
    ] {
        let r = run(&mut s, command, params);
        let solved = run(&mut s, "joint.solve", json!({"quiet": true}));
        assert_eq!(solved["errors"].as_array().map(Vec::len), Some(1), "{command}: {solved}");
        assert_eq!(r["failing_joints"], solved["errors"], "{command}: {r}");
        assert_eq!((&r["failing_joints"][0]["joint"], &r["failing_joints"][0]["name"]), (&json!(joint), &json!("PinInHole")), "{command}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.joint_issues().is_empty(), "{command} undone: {:?}", s.joint_issues());
    }

    let mut sound = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let r = run(&mut sound, "timeline.suppress", json!({"feature": row, "suppressed": true}));
    assert_eq!(r["failing_joints"][0]["name"], "PinInHole", "the first change after the design is opened: {r}");

    run(&mut s, "timeline.edit", json!({"feature": row, "set": {"pattern.count1": "3"}}));
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut opened] {
        let again = run(s, "timeline.edit", json!({"feature": row, "set": {"pattern.count1": "2"}}));
        assert!(again.get("failing_joints").is_none(), "it failed before: {again}");
    }
    let back = run(&mut s, "timeline.edit", json!({"feature": row, "set": {"pattern.count1": "4"}}));
    assert!(back.get("failing_joints").is_none() && s.joint_issues().is_empty(), "{back}");
    run(&mut s, "timeline.suppress", json!({"feature": row, "suppressed": true}));
    let back = run(&mut s, "timeline.suppress", json!({"feature": row, "suppressed": false}));
    assert!(back.get("failing_joints").is_none() && s.joint_issues().is_empty(), "{back}");
}

/// A change that leaves the joints working, and one in a design without any, name none (#43993).
#[test]
fn a_change_that_breaks_no_joint_names_none() {
    let (mut s, row, _) = pin_in_the_last_hole();
    for (command, params) in [
        ("timeline.edit", json!({"feature": row, "set": {"pattern.count1": "5"}})),
        ("timeline.edit", json!({"feature": "Hole", "set": {"diameter": "7"}})),
        ("timeline.reorder", json!({"feature": row, "position": 2})),
    ] {
        let r = run(&mut s, command, params);
        assert!(r.get("failing_joints").is_none(), "{command}: {r}");
    }
    let mut plain = Session::default();
    run(&mut plain, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box"}));
    let r = run(&mut plain, "timeline.edit", json!({"feature": "Box", "set": {"length": "20"}}));
    assert!(r.get("failing_joints").is_none(), "{r}");
}

/// Where the joint's part stands, as its body's size.
fn size_of(s: &mut Session, component: &str) -> Vec3 {
    let at = occ(s, component);
    let m = solidcraft_doc::joints::occurrence_world(&s.doc, at);
    let body = s.model.state().bodies.iter().find(|b| b.name == component).map(|b| b.body.exact_bounds().unwrap()).unwrap();
    let corners = [body.min, body.max].map(|p| solidcraft_doc::apply_point(&m, p));
    let d = corners[1] - corners[0];
    Vec3::new(d.x.abs(), d.y.abs(), d.z.abs())
}

/// A base plate and a lid above it, each in its own component.
fn base_and_lid() -> Session {
    let mut s = Session::default();
    for (name, size, corner) in [("Base", [80, 40, 5], [0, 0, 0]), ("Lid", [60, 20, 4], [0, 0, 60])] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    s
}

/// A `face` point on a face's border is on its neighbour too, so it does not say which is meant: the
/// joint is made on one of them, and the reply names the face taken and the others there. A point
/// inside a face, or a face by its name, gives no warning (#18255).
#[test]
fn a_face_point_on_a_border_says_which_face_was_taken() {
    let bottom = face_name(&mut base_and_lid(), "Lid", Vec3::new(30.0, 10.0, 60.0));
    let join = |b: Value| {
        let mut s = base_and_lid();
        let made = run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [20, 20, 5]}, "b": b}));
        let Snap::FaceCenter { face: Some(face), .. } = s.doc.assembly.joints[0].b.snap.clone() else { panic!("{made}") };
        (made, face, size_of(&mut s, "Lid"))
    };
    for inside in [json!({"face": [30, 10, 60]}), json!({"face": [0.001, 10, 60]}), json!({"face": bottom.clone()})] {
        let (made, face, size) = join(inside);
        assert!(made.get("warnings").is_none(), "{made}");
        assert_eq!(face, bottom);
        assert!(near(size, Vec3::new(60.0, 20.0, 4.0)), "{size:?}");
    }
    // An edge has two faces, a corner three: every one of them is named once.
    for (at, faces) in [([0, 10, 60], 2), ([60, 10, 60], 2), ([0, 0, 60], 3), ([60, 20, 60], 3)] {
        let (made, face, _) = join(json!({"face": at}));
        let said = made["warnings"].as_array().cloned().unwrap_or_default();
        assert_eq!(said.len(), 1, "{made}");
        let said = said[0].as_str().unwrap();
        assert!(said.starts_with("b: ") && said.contains(&format!("`{face}` was taken")) && said.contains(&format!("`{bottom}`")), "{said}");
        assert_eq!(said.matches('`').count(), 2 * faces, "{said}");
    }
}

/// The other commands that take a `face` point for a joint origin say it too, and an edited side.
#[test]
fn a_named_origin_a_mate_and_an_edited_joint_say_it_too() {
    let mut s = base_and_lid();
    let said = |r: &Value| r["warnings"].as_array().map_or(0, Vec::len);
    let edge = json!({"face": [0, 10, 60]});
    assert_eq!(said(&run(&mut s, "joint.origin", json!({"name": "In", "face": [30, 10, 60]}))), 0);
    assert_eq!(said(&run(&mut s, "joint.origin", json!({"name": "On", "face": [0, 10, 60]}))), 1);
    let mate = run(&mut s, "assembly.constraint.create", json!({"type": "mate", "a": {"face": [20, 20, 5]}, "b": edge.clone()}));
    assert_eq!(said(&mate), 1, "{mate}");

    let mut s = base_and_lid();
    let made = run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [20, 20, 5]}, "b": {"face": [30, 10, 60]}}));
    let joint = made["joint"].clone();
    let edited = run(&mut s, "joint.edit", json!({"joint": joint.clone(), "a": {"face": [0, 20, 5]}}));
    assert_eq!(said(&edited), 1, "{edited}");
    assert!(edited["warnings"][0].as_str().unwrap().starts_with("a: "), "{edited}");
    assert_eq!(said(&run(&mut s, "joint.edit", json!({"joint": joint, "a": {"face": [20, 20, 5]}}))), 0);
}

/// A point on a hole's rim is on its wall and on the flat face around it: the wall's round end is
/// the hole's centre, the flat face's origin its own, so the reply says it. On a disc's rim both
/// give the disc's centre facing out, so there is nothing to say.
#[test]
fn a_rim_whose_faces_give_the_same_origin_says_nothing() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Disc"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 5, "center": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let made = run(&mut s, "joint.origin", json!({"name": "Rim", "face": [10, 0, 5]}));
    assert!(made.get("warnings").is_none(), "{made}");

    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [100, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": [115, 15, 5], "diameter": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let made = run(&mut s, "joint.origin", json!({"name": "Hole rim", "face": [120, 15, 5]}));
    assert_eq!(made["warnings"].as_array().map_or(0, Vec::len), 1, "{made}");
}

/// `keep_in_place` leaves the parts where they are and still says which face was taken.
#[test]
fn an_edit_that_keeps_the_parts_in_place_says_a_border_pick_too() {
    let mut s = base_and_lid();
    let made = run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [20, 20, 5]}, "b": {"face": [30, 10, 60]}}));
    let lid = occ(&s, "Lid");
    let stood = solidcraft_doc::joints::occurrence_world(&s.doc, lid);
    let mut edit = |face: Value| run(&mut s, "joint.edit", json!({"joint": made["joint"], "a": {"face": face}, "keep_in_place": true}));

    let edge = edit(json!([0, 20, 5]));
    let said = edge["warnings"].as_array().cloned().unwrap_or_default();
    assert_eq!(said.len(), 1, "{edge}");
    assert!(said[0].as_str().unwrap().starts_with("a: the point [0, 20, 5] is on the border"), "{edge}");
    let inside = edit(json!([20, 20, 5]));
    assert!(inside.get("warnings").is_none(), "{inside}");

    let stands = solidcraft_doc::joints::occurrence_world(&s.doc, lid);
    assert!(solidcraft_doc::joints::transform_mismatch(&stood, &stands).0 < 1e-6, "the lid stays where it was");
}

/// A part in the second placement of a sub-assembly is picked through that placement: its faces are
/// the part's there as well, so a border pick says the same as on the first.
#[test]
fn a_border_pick_on_a_part_in_a_copied_sub_assembly_says_it_too() {
    let nested = || {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base", "parent": "root"}));
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Base"}));
        run(&mut s, "component.create", json!({"name": "Sub", "parent": "root", "grounded": false}));
        run(&mut s, "component.create", json!({"name": "Lid", "parent": "Sub"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [0, 0, 60], "body_name": "Lid"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let sub = occ(&s, "Sub");
        run(&mut s, "occurrence.copy", json!({"occurrence": sub, "translate": [200, 0, 0]}));
        s
    };
    for (x, copied) in [(0, false), (200, true)] {
        for (dx, warnings) in [(0, 1), (30, 0)] {
            let mut s = nested();
            let made = run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [20, 20, 5]}, "b": {"face": [x + dx, 10, 60]}}));
            if copied {
                assert!(!s.doc.assembly.joints[0].b.inside.is_empty(), "picked through the copy: {made}");
            }
            assert_eq!(made["warnings"].as_array().map_or(0, Vec::len), warnings, "x {x} + {dx}: {made}");
        }
    }
}

#[test]
fn torus_face_gives_centre_and_axis_as_joint_origin() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Ring"}));
    run(&mut s, "solid.torus", json!({"major": 10, "minor": 2, "body_name": "T"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 4, "body_name": "C", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let ring = occ(&s, "Ring");
    let pin = occ(&s, "Pin");
    run(&mut s, "occurrence.ground", json!({"occurrence": ring, "grounded": false}));
    run(&mut s, "occurrence.ground", json!({"occurrence": pin, "grounded": true}));
    let r = run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "a": {"face": [12, 0, 0], "body": "T"},
            "b": {"circle": [4, 0, 4], "body": "C"},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["conflicts"], json!([]), "{r}");
    let placed = place(&s, "Ring", Vec3::ZERO);
    assert!(near(placed, Vec3::new(0.0, 0.0, 4.0)), "placed={placed:?}, r={r}");
    assert!(matches!(s.doc.assembly.joints[0].a.snap, Snap::CircleCenter { face: Some(_), end: None, .. }));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut s2 = Session::new(reopened);
    s2.refresh();
    let m = solidcraft_doc::joints::resolve_origin(&s2.doc, &s2.model.state(), &s2.doc.assembly.joints[0].a).unwrap();
    assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::ZERO));
    assert!(near(Vec3::new(m[2][0], m[2][1], m[2][2]), Vec3::Z));
}

#[test]
fn torus_joint_origin_tilted_partial_offset_and_redefine() {
    let mut s = Session::default();
    let torus_feat =
        run(&mut s, "solid.torus", json!({"center": [25, -10, 5], "major": 10, "minor": 2, "body_name": "T"}))["feature"].as_u64().unwrap();
    let pick = Vec3::new(37.0, -10.0, 5.0);
    let face_name = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), 0, pick, true).unwrap();

    for (name, origin) in [
        ("ByFace", json!({"occurrence": 0, "face": [37, -10, 5], "name": "ByFace"})),
        ("ByCircle", json!({"occurrence": 0, "circle": [37, -10, 5], "name": "ByCircle"})),
        ("ByName", json!({"occurrence": 0, "face": face_name, "name": "ByName"})),
    ] {
        run(&mut s, "joint.origin", origin);
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap().origin;
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(25.0, -10.0, 5.0)), "{name}: {m:?}");
        assert!(near(Vec3::new(m[2][0], m[2][1], m[2][2]), Vec3::Z), "{name}: {m:?}");
    }

    // Legacy `Snap::FaceCenter` naming a torus face also resolves to its centre and axis.
    let legacy = solidcraft_doc::joints::JointOrigin::new(0, Snap::FaceCenter { pick, face: Some(face_name), x: None, mesh_centre: false });
    let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &legacy).unwrap();
    assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(25.0, -10.0, 5.0)));
    assert!(near(Vec3::new(m[2][0], m[2][1], m[2][2]), Vec3::Z));

    // Cut the torus in half to form a partial torus (groove/eye) and verify it still resolves
    // and follows parametric redefine.
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, -30, 5], "operation": "cut"}));
    run(&mut s, "joint.origin", json!({"occurrence": 0, "face": [35, -10, 3], "name": "Partial"}));
    let check_partial = |s: &Session, expected_centre: Vec3| {
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == "Partial").unwrap().origin;
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), expected_centre), "got {m:?}");
        assert!(near(Vec3::new(m[2][0], m[2][1], m[2][2]), Vec3::Z), "got {m:?}");
    };
    check_partial(&s, Vec3::new(25.0, -10.0, 5.0));

    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": torus_feat, "command": "solid.torus", "params": {"center": [28, -10, 5], "major": 12, "minor": 2, "body_name": "T"}}),
    );
    check_partial(&s, Vec3::new(28.0, -10.0, 5.0));

    // Body offset shifts the resolved torus origin.
    let shift = solidcraft_doc::rigid(Vec3::new(10.0, 20.0, 30.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("T".into(), shift);
    s.refresh();
    check_partial(&s, Vec3::new(38.0, 10.0, 35.0));

    // Revolved torus with a non-Z axis (+Y).
    let mut s_y = Session::default();
    run(&mut s_y, "sketch.create", json!({"plane": "XY", "name": "RingSk"}));
    run(&mut s_y, "sketch.circle.center", json!({"center": [10, 0], "radius": 2}));
    run(&mut s_y, "solid.revolve", json!({"sketch": "RingSk", "axis": "Y", "angle": "360 deg"}));
    run(&mut s_y, "joint.origin", json!({"occurrence": 0, "face": [12, 0, 0], "name": "YAxis"}));
    let o = &s_y.doc.assembly.origins.iter().find(|o| o.name == "YAxis").unwrap().origin;
    let m = solidcraft_doc::joints::resolve_origin(&s_y.doc, &s_y.model.state(), o).unwrap();
    assert!(near(Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::ZERO), "got {m:?}");
    assert!(Vec3::new(m[2][0], m[2][1], m[2][2]).dot(Vec3::Y).abs() > 1.0 - 1e-6, "got {m:?}");
}

#[test]
fn torus_constraints_and_refusals() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 10, "body_name": "C"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Ring"}));
    run(&mut s, "solid.torus", json!({"center": [30, 0, 0], "major": 10, "minor": 2, "body_name": "T"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pin = occ(&s, "Pin");
    let ring = occ(&s, "Ring");
    run(&mut s, "occurrence.ground", json!({"occurrence": pin, "grounded": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": ring, "grounded": false}));

    // Concentric constraint between cylinder and torus face succeeds with 2 DOF.
    let r = run(
        &mut s,
        "assembly.constraint.create",
        json!({
            "type": "concentric",
            "a": {"occurrence": pin, "circle": [4, 0, 10]},
            "b": {"occurrence": ring, "face": [42, 0, 0]},
        }),
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    let dof = r["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == json!(ring));
    assert_eq!(dof.unwrap()["dof"], json!(2), "{r}");

    // Tangent constraint requires a single cylinder radius and refuses a torus face cleanly.
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 4, "body_name": "P"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let err = s
        .execute(
            "assembly.constraint.create",
            &json!({
                "type": "tangent",
                "a": {"occurrence": "Plate", "face": [10, 10, 4]},
                "b": {"occurrence": ring, "face": [12, 0, 0]},
            }),
        )
        .expect_err("tangent on torus must be refused")
        .to_string();
    assert!(err.contains("no single cylinder radius"), "{err}");

    // Passing `end` on a torus face refuses cleanly without an empty ends list.
    let end_err = s
        .execute("joint.origin", &json!({"occurrence": ring, "circle": [12, 0, 0], "end": "Top", "name": "BadEnd"}))
        .expect_err("torus has no circular end face")
        .to_string();
    assert!(end_err.contains("no circular end face"), "{end_err}");
}

#[test]
fn torus_rounding_rim_picks_give_rim_centre_not_torus_centre() {
    let origin_at = |s: &mut Session, name: &str, params: Value| {
        let mut p = params;
        p["occurrence"] = json!(0);
        p["name"] = json!(name);
        run(s, "joint.origin", p);
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap().origin;
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]))
    };

    // Pin: diameter 20, height 10, top edge rounded by 1.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 10, "body_name": "Pin"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 10]], "radius": 1, "body": "Pin"}));
    let (at, _) = origin_at(&mut s, "PinRim", json!({"circle": [9, 0, 10]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 10.0)), "pin rim without z: {at:?}");
    let (at, z) = origin_at(&mut s, "PinRimZ", json!({"circle": [9, 0, 10], "z": [0, 0, 1]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 10.0)) && near(z, Vec3::Z), "pin rim with z: {at:?} {z:?}");
    let (at, _) = origin_at(&mut s, "PinCentre", json!({"circle": [0, 0, 10]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 10.0)), "pin centre: {at:?}");
    let mid = 9.0 + std::f64::consts::FRAC_1_SQRT_2;
    let (at, _) = origin_at(&mut s, "PinRoundMid", json!({"circle": [mid, 0, mid]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 9.0)), "pin rounding middle: {at:?}");

    // Hole: diameter 10 in a 10 mm plate, mouth rounded by 2.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "diameter": 10, "height": 12, "operation": "cut", "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 10]], "radius": 2, "body": "Plate"}));
    let (at, _) = origin_at(&mut s, "HoleRim", json!({"circle": [7, 0, 10]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 10.0)), "hole rim without z: {at:?}");
    let (at, z) = origin_at(&mut s, "HoleRimZ", json!({"circle": [7, 0, 10], "z": [0, 0, 1]}));
    assert!(near(at, Vec3::new(0.0, 0.0, 10.0)) && near(z, Vec3::Z), "hole rim with z: {at:?} {z:?}");

    // Boss: diameter 10, foot rounded by 2.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5], "body_name": "Boss"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "diameter": 10, "height": 10, "operation": "join", "body_name": "Boss"}));
    run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 2, "body": "Boss"}));
    let (at, _) = origin_at(&mut s, "BossRim", json!({"circle": [7, 0, 0]}));
    assert!(near(at, Vec3::ZERO), "boss rim: {at:?}");
}

#[test]
fn torus_on_large_part_does_not_steal_off_surface_circle_picks() {
    let origin_at = |s: &mut Session, name: &str, params: Value| {
        let mut p = params;
        p["occurrence"] = json!(0);
        p["name"] = json!(name);
        run(s, "joint.origin", p);
        let o = &s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap().origin;
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap();
        (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]))
    };

    // Rod of 3 mm diameter with two half-circle bends of radius 75 in a row.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1.5}));
    run(&mut s, "solid.revolve", json!({"sketch": "S1", "axis": {"origin": [75, 0, 0], "dir": [0, 0, 1]}, "angle": "180 deg", "body_name": "Rod"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S2"}));
    run(&mut s, "sketch.circle.center", json!({"center": [150, 0], "radius": 1.5}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "S2", "axis": {"origin": [225, 0, 0], "dir": [0, 0, -1]}, "angle": "180 deg", "operation": "join", "body_name": "Rod"}),
    );
    let (at, z) = origin_at(&mut s, "BetweenBends", json!({"circle": [150, 0, 0], "z": [0, 1, 0]}));
    assert!(near(at, Vec3::new(150.0, 0.0, 0.0)) && near(z, Vec3::Y), "between bends: {at:?} {z:?}");
    let (at, _) = origin_at(&mut s, "OnBend", json!({"circle": [75, 76.5, 0]}));
    assert!(near(at, Vec3::new(75.0, 0.0, 0.0)), "on first bend: {at:?}");

    // Plate 600 x 600 x 8.7 with a hole of 3 mm diameter, its mouth rounded by 3.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 600, "width": 600, "height": 8.7, "corner": [0, 0, 0], "body_name": "BigPlate"}));
    run(&mut s, "solid.cylinder", json!({"base": [300, 300, -1], "diameter": 3, "height": 11, "operation": "cut", "body_name": "BigPlate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[301.5, 300, 8.7]], "radius": 3, "body": "BigPlate"}));
    let (at, _) = origin_at(&mut s, "MouthCentre", json!({"circle": [300, 300, 8.7]}));
    assert!(near(at, Vec3::new(300.0, 300.0, 8.7)), "mouth centre without z: {at:?}");
    let (at, z) = origin_at(&mut s, "MouthCentreZ", json!({"circle": [300, 300, 8.7], "z": [0, 0, 1]}));
    assert!(near(at, Vec3::new(300.0, 300.0, 8.7)) && near(z, Vec3::Z), "mouth centre with z: {at:?} {z:?}");
    let (at, _) = origin_at(&mut s, "MouthRim", json!({"circle": [304.5, 300, 8.7]}));
    assert!(near(at, Vec3::new(300.0, 300.0, 8.7)), "mouth rim: {at:?}");
}
