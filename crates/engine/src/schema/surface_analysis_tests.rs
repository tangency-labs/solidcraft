use solidcraft_derive::json;

use super::{AnalysisParams, OverhangParams};
use crate::Session;
use crate::schema::input_schema_for;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors};
use crate::status_items::StatusSetting;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<AnalysisParams>(), &["off"]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[("inspect.analysis", json!({"off": "yes"})), ("inspect.analysis", json!({"off": 1}))]);
}

#[test]
fn overhang_contract_exposes_build_direction_angle_and_clear() {
    assert_keys(input_schema_for::<OverhangParams>(), &["angle", "clear", "direction"]);
}

#[test]
fn overhang_is_a_view_analysis_with_editable_settings() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 12, "width": 10, "height": 8})).unwrap();
    let model_revision = s.model_revision();
    let undo = s.undo.len();

    let default = s.execute("inspect.overhang", &json!({})).unwrap();
    assert_eq!(default["analysis"], json!({"type":"overhang","direction":[0.0,0.0,1.0],"angle":45.0}));
    assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], "inspect.overhang");

    let axis = s.execute("inspect.overhang", &json!({"direction":"X"})).unwrap();
    assert_eq!(axis["analysis"]["direction"], json!([1.0, 0.0, 0.0]));

    let changed = s.execute("inspect.overhang", &json!({"direction":{"x":0,"y":-4,"z":0},"angle":90})).unwrap();
    assert_eq!(changed["analysis"], json!({"type":"overhang","direction":[0.0,-1.0,0.0],"angle":90.0}));
    let items = s.status_items();
    let [item] = items.as_slice() else { panic!("expected one analysis status item, got {items:?}") };
    assert_eq!(item.setting, StatusSetting::Overhang { direction: [0.0, -1.0, 0.0], angle_deg: 90.0 });
    assert!(item.has_key);
    assert_eq!(item.clear.command, "inspect.overhang");
    assert!(item.clear.params.clear);

    let cleared = s.execute("inspect.overhang", &json!({"clear":true})).unwrap();
    assert_eq!(cleared["analysis"], json!(null));
    assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], json!(null));
    assert_eq!(s.model_revision(), model_revision);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn overhang_rejects_invalid_settings_without_replacing_the_active_analysis() {
    let mut s = Session::default();
    s.execute("inspect.overhang", &json!({"angle":0})).unwrap();
    let before = s.analysis;
    for params in [
        json!({"direction":[0,0,0]}),
        json!({"direction":[0,1]}),
        json!({"angle":-1}),
        json!({"angle":90.01}),
        json!({"angle":1e12}),
        json!({"angle":"45"}),
        json!({"clear":"yes"}),
    ] {
        assert!(s.execute("inspect.overhang", &params).is_err(), "accepted {params}");
        assert_eq!(s.analysis, before);
    }
}

/// The view analyses are one group: turning one on turns the one on before off, and
/// `inspect.analysis` names the one on and turns it off.
#[test]
fn one_view_analysis_is_on_at_a_time() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 5, "height": 10})).unwrap();
    let active = |s: &mut Session| s.execute("inspect.analysis", &json!({})).unwrap()["active"].clone();
    assert_eq!(active(&mut s), json!(null));
    s.execute("inspect.zebra", &json!({})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.zebra"));
    s.execute("inspect.curvature_comb", &json!({"edges": [[0, 5, 10]]})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.curvature_comb"));
    assert!(s.analysis.is_none(), "the zebra stripes went off");
    s.execute("inspect.isocurve", &json!({"faces": [[0, 5, 5]]})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.isocurve"));
    assert!(s.comb.is_none(), "the combs went off");
    s.execute("inspect.continuity", &json!({})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.continuity"));
    assert!(s.isocurves.is_empty(), "the isocurves went off");
    s.execute("inspect.draft", &json!({})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.draft"));
    assert!(s.continuity.is_empty(), "the seams went off");
    // Turning on the comb with nothing picked yet.
    s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap();
    assert_eq!(active(&mut s), json!("inspect.curvature_comb"));
    assert_eq!(s.execute("inspect.analysis", &json!({"off": true})).unwrap()["active"], json!(null));
    assert!(s.comb.is_none() && s.analysis.is_none());
}
