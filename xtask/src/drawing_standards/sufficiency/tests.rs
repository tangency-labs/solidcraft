use serde_json::{Value, json};

use super::{Finding, SheetBundle, Standard, evaluate};

/// A 40 × 30 × 12 plate with a shoulder at Z=5 and a through hole Ø4 at (12, 9).
/// X=0, 12 and 40 can be dimensioned by two chain members. A third 40 repeats the chain.
fn plate() -> Value {
    json!({
        "sheet": "sheet-1",
        "views": [{"view":"top"}, {"view":"front"}],
        "view_info": {
            "top": {"direction":{"x":[1,0,0],"y":[0,1,0]}},
            "front": {"direction":{"x":[1,0,0],"y":[0,0,1]}}
        },
        "dimensions": [],
        "sufficiency": {
            "views": ["top", "front"],
            "dimensions": {},
            "bodies": {
                "Plate": {
                    "bbox": {"min":[0,0,0], "max":[40,30,12]},
                    "planes": {
                        "top": {"centroid":[10,15,12], "plane_normal":[0,0,1]},
                        "step": {"centroid":[30,15,5], "plane_normal":[0,0,1]},
                        "base": {"centroid":[20,15,0], "plane_normal":[0,0,-1]}
                    },
                    "edges": {
                        "x": edge([0.,0.,0.], [40.,0.,0.], 40.),
                        "xmin": edge([0.,0.,0.], [0.,30.,0.], 30.),
                        "xmax": edge([40.,0.,0.], [40.,30.,0.], 30.),
                        "z0": edge([0.,0.,0.], [0.,0.,12.], 12.),
                        "shoulder": edge([40.,0.,0.], [40.,0.,5.], 5.),
                        "rim|wall~2": {
                            "length": 4. * std::f64::consts::PI,
                            "round": {"center":[12,9,12], "axis":[0,0,1], "diameter":4}
                        }
                    },
                    "holes": [{"center":[12,9,12],"axis":[0,0,-1],"diameter":4,"depth":12}],
                    "cylinders": [{"names":["wall"],"round":{"center":[12,9,6],"axis":[0,0,1],"diameter":4}}]
                }
            }
        }
    })
}

fn edge(start: [f64; 3], end: [f64; 3], length: f64) -> Value {
    json!({"start":start, "end":end, "length":length})
}

fn add(bundle: &mut Value, id: &str, view: &str, kind: Value, value: f64, members: &[f64]) {
    bundle["dimensions"].as_array_mut().unwrap().push(json!({"dimension":id, "view":view, "status":"ok", "drawn":true}));
    bundle["sufficiency"]["dimensions"][id] = json!({
        "record":{"kind":kind},"value":value,"members":members.iter().map(|value| json!({"value":value})).collect::<Vec<_>>()
    });
}

fn findings(bundle: Value) -> Vec<Finding> {
    let bundle: SheetBundle = serde_json::from_value(bundle).unwrap();
    evaluate(&bundle, bundle.sufficiency.as_ref().unwrap(), Standard::Asme)
}

fn named(name: &str) -> Value {
    json!({"body":"Plate","name":name})
}

fn point(edges: &[&str], centre: bool) -> Value {
    json!({"body":"Plate","edges":edges,"centre":centre})
}

fn length(name: &str, direction: &str) -> Value {
    json!({"length":{"edge":named(name),"direction":direction,"reading":"projected"}})
}

fn locate(bundle: &mut Value, id: &str, direction: &str, value: f64) {
    let origin = point(&["x", "xmin"], false);
    let hole = point(&["rim|wall~2"], true);
    add(bundle, id, "top", json!({"ordinate":{"origin":origin,"targets":[hole],"direction":direction}}), value, &[value]);
}

fn dimension_extents_and_step(bundle: &mut Value) {
    add(bundle, "width", "top", length("x", "horizontal"), 40., &[]);
    add(bundle, "depth", "top", length("xmin", "vertical"), 30., &[]);
    add(bundle, "height", "front", length("z0", "vertical"), 12., &[]);
    add(bundle, "step", "front", json!({"faces":{"a":named("base"),"b":named("step"),"direction":"aligned"}}), 5., &[]);
}

#[test]
fn lists_each_missing_feature_by_model_geometry() {
    let out = findings(plate());
    assert_eq!(out.len(), 6);
    assert_eq!(out.iter().filter(|f| f.rule_id == "sufficiency.missing_overall").count(), 3);
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.unconnected_step" && f.message.contains("Z step at 5.000000")));
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.missing_hole_location" && f.message.contains("along X and Y")));
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.missing_diameter" && f.message.contains("4.000000 mm")));
}

#[test]
fn defines_the_plate_across_two_views_with_face_and_rim_references() {
    let mut bundle = plate();
    dimension_extents_and_step(&mut bundle);
    locate(&mut bundle, "hole-x", "horizontal", 12.);
    locate(&mut bundle, "hole-y", "vertical", 9.);
    add(&mut bundle, "diameter", "top", json!({"radial":{"edge":named("rim|wall~2"),"diameter":true}}), 4., &[]);
    assert_eq!(findings(bundle), []);
}

#[test]
fn flags_direct_repeats_cycles_and_a_second_diameter() {
    let mut bundle = plate();
    let origin = point(&["x", "xmin"], false);
    let end = point(&["x", "xmax"], false);
    let hole = point(&["rim|wall~2"], true);
    add(&mut bundle, "chain", "top", json!({"chain":{"points":[origin,hole,end],"direction":"horizontal"}}), 40., &[12., 28.]);
    add(&mut bundle, "overall", "front", length("x", "horizontal"), 40., &[]);
    add(&mut bundle, "repeat", "top", length("x", "horizontal"), 40., &[]);
    add(&mut bundle, "from-xmax", "top", json!({"baseline":{"origin":end,"targets":[hole],"direction":"horizontal"}}), 28., &[28.]);
    add(&mut bundle, "diameter", "front", json!({"cylinder":{"face":named("wall")}}), 4., &[]);
    add(&mut bundle, "second-diameter", "top", json!({"radial":{"edge":named("rim|wall~2"),"diameter":true}}), 4., &[]);
    let out = findings(bundle);
    for (id, rule) in [
        ("overall", "implied_distance"),
        ("repeat", "duplicate_distance"),
        ("from-xmax", "duplicate_distance"),
        ("second-diameter", "duplicate_diameter"),
    ] {
        assert!(out.iter().any(|f| f.object.as_deref() == Some(id) && f.rule_id == format!("sufficiency.{rule}")), "{out:?}");
    }
    assert!(!out.iter().any(|f| f.rule_id == "sufficiency.missing_overall" && f.message.contains("width")));
}

#[test]
fn never_credits_hidden_stale_or_radius_only_annotations() {
    let mut bundle = plate();
    dimension_extents_and_step(&mut bundle);
    locate(&mut bundle, "hole-x", "horizontal", 12.);
    locate(&mut bundle, "hole-y", "vertical", 9.);
    bundle["dimensions"][5]["drawn"] = json!(false);
    bundle["dimensions"][3]["status"] = json!("overridden");
    add(&mut bundle, "radius", "top", json!({"radial":{"edge":named("rim|wall~2")}}), 2., &[]);
    let out = findings(bundle);
    assert_eq!(out.len(), 3, "{out:?}");
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.missing_hole_location" && f.message.ends_with("along Y.")));
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.missing_diameter"));
    assert!(out.iter().any(|f| f.rule_id == "sufficiency.unconnected_step"));
}

#[test]
fn equal_nominal_coordinates_do_not_locate_another_hole() {
    let mut bundle = plate();
    bundle["sufficiency"]["bodies"]["Plate"]["holes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"center":[12,21,12],"axis":[0,0,-1],"diameter":4,"depth":12}));
    locate(&mut bundle, "hole-x", "horizontal", 12.);
    locate(&mut bundle, "hole-y", "vertical", 9.);
    let out = findings(bundle);
    let hole = out.iter().find(|f| f.rule_id == "sufficiency.missing_hole_location").unwrap();
    assert!(hole.message.contains("21.000000") && hole.message.ends_with("along X and Y."), "{hole:?}");
}

#[test]
fn a_closed_loop_locates_one_hole_again_from_another_origin() {
    let mut bundle = plate();
    add(&mut bundle, "width", "top", length("x", "horizontal"), 40., &[]);
    locate(&mut bundle, "from-left", "horizontal", 12.);
    add(
        &mut bundle,
        "from-right",
        "top",
        json!({"linear":{
            "a":point(&["x","xmax"],false),"b":point(&["rim|wall~2"],true),"direction":"horizontal","reading":"projected"
        }}),
        28.,
        &[],
    );
    let out = findings(bundle);
    assert!(out.iter().any(|f| f.object.as_deref() == Some("from-right") && f.checklist == "36,45"));
}

#[test]
fn a_dimension_on_one_placement_does_not_cover_its_copy() {
    let mut bundle = plate();
    let first = &mut bundle["sufficiency"]["bodies"]["Plate"];
    first["definition"] = json!("Plate");
    first["path"] = json!([1]);
    let mut copy = first.clone();
    copy["path"] = json!([2]);
    bundle["sufficiency"]["bodies"]["Plate (Copy)"] = copy;
    add(
        &mut bundle,
        "width",
        "top",
        json!({"length":{"edge":{"body":"Plate","name":"x","path":[1]},"direction":"horizontal","reading":"projected"}}),
        40.,
        &[],
    );
    let out = findings(bundle);
    let widths: Vec<_> = out.iter().filter(|f| f.rule_id == "sufficiency.missing_overall" && f.message.contains("overall width")).collect();
    assert_eq!(widths.len(), 1, "{out:?}");
    assert_eq!(widths[0].object.as_deref(), Some("Plate (Copy)"));
}

#[test]
fn a_parenthesized_reference_dimension_does_not_overdefine_a_size() {
    let mut bundle = plate();
    dimension_extents_and_step(&mut bundle);
    add(&mut bundle, "reference", "front", length("x", "horizontal"), 40., &[]);
    bundle["sufficiency"]["dimensions"]["reference"]["text"] = json!("(40)");
    assert!(!findings(bundle).iter().any(|f| f.rule_id == "sufficiency.duplicate_distance"));
}

#[test]
fn a_tilted_hole_needs_two_independent_directions_in_its_auxiliary_view() {
    let mut bundle = plate();
    bundle["views"].as_array_mut().unwrap().push(json!({"view":"auxiliary"}));
    bundle["sufficiency"]["views"].as_array_mut().unwrap().push(json!("auxiliary"));
    bundle["view_info"]["auxiliary"] = json!({"direction":{"x":[1,0,0],"y":[0,0.8,-0.6]}});
    let model = &mut bundle["sufficiency"]["bodies"]["Plate"];
    model["holes"][0]["center"] = json!([12, 10, 12]);
    model["holes"][0]["axis"] = json!([0, -0.6, -0.8]);
    model["edges"]["rim|wall~2"]["round"]["center"] = json!([12, 10, 12]);
    model["edges"]["rim|wall~2"]["round"]["axis"] = json!([0, 0.6, 0.8]);

    let a = point(&["x", "xmin"], false);
    let b = point(&["rim|wall~2"], true);
    add(&mut bundle, "along-x", "auxiliary", json!({"linear":{"a":a,"b":b,"direction":"horizontal","reading":"projected"}}), 12., &[]);
    assert!(findings(bundle.clone()).iter().any(|f| f.message.contains("second independent location")));

    add(&mut bundle, "across-bore", "auxiliary", json!({"linear":{"a":a,"b":b,"direction":"vertical","reading":"projected"}}), 0.8, &[]);
    assert!(!findings(bundle).iter().any(|f| f.rule_id == "sufficiency.missing_hole_location"));
}
