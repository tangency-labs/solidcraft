use cad_geom::det::DetMath;
use solidcraft_derive::json;

use super::{AnalysisParams, OverhangParams, OverhangReportParams, ZebraLight, ZebraParams, ZebraPattern};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors};
use crate::schema::{ParamCheck, input_schema_for};
use crate::status_items::StatusSetting;
use crate::{Session, SurfaceAnalysis};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<AnalysisParams>(), &["off"]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[("inspect.analysis", json!({"off": "yes"})), ("inspect.analysis", json!({"off": 1}))]);
}

/// Zebra's isophotes are a choice within Zebra: without `pattern` the command shades, answers and
/// describes itself as it always has.
#[test]
fn zebra_shows_isophotes_only_when_asked() {
    use solidcraft_viewport::AnalysisMode;
    assert_keys(input_schema_for::<ZebraParams>(), &["clear", "light", "pattern", "stripes"]);
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 12, "width": 10, "height": 8})).unwrap();
    let undo = s.undo.len();

    for params in [json!({}), json!({"pattern": "reflection"}), json!({"pattern": null, "light": null}), json!({"stripes": 12})] {
        let reply = s.execute("inspect.zebra", &params).unwrap();
        assert_eq!(reply["analysis"], json!({"type":"zebra","stripes":12.0}), "{params}");
        assert_eq!(s.analysis_mode(), Some(AnalysisMode::Zebra { stripes: 12.0, direction: cad_values::Vec3::Z, width: 0.5 }), "{params}");
        assert_eq!(serde_json::to_value(&s.status_items()[0].setting).unwrap(), json!({"type":"zebra","stripes":12.0}), "{params}");
    }

    let z = cad_values::Vec3::Z;
    for (light, direction) in [
        (json!(null), z),
        (json!({"direction": "Z"}), z),
        (json!({"direction": [0, 0, 250]}), z),
        (json!({"direction": [0, -3, 4]}), cad_values::Vec3::new(0.0, -0.6, 0.8)),
    ] {
        let params = json!({"pattern": "isophote", "light": light, "stripes": 20});
        let reply = s.execute("inspect.zebra", &params).unwrap();
        let Some(AnalysisMode::Isophotes { stripes, light }) = s.analysis_mode() else { panic!("{params}: {:?}", s.analysis_mode()) };
        let (at, want): ([f64; 3], [f64; 3]) = (light.into(), direction.into());
        assert!(stripes == 20.0 && at.iter().zip(want).all(|(a, w)| (a - w).abs() < 1e-12), "{params}: {stripes} {light:?}");
        assert_eq!(reply["analysis"], json!({"type":"zebra","stripes":20.0,"pattern":"isophote","light":{"direction":at}}), "{params}");
        let setting = StatusSetting::Zebra {
            stripes: 20.0,
            pattern: ZebraPattern::Isophote,
            light: Some(ZebraLight { direction: at, at: None, width_mm: None }),
        };
        assert_eq!(s.status_items()[0].setting, setting, "{params}");
    }
    assert_eq!(s.undo.len(), undo, "a view setting makes no undo step");

    // A session's state saved before the isophotes reads as the reflection it was.
    let old: SurfaceAnalysis = serde_json::from_value(json!({"type": "zebra", "stripes": 9.0})).unwrap();
    assert_eq!(old, SurfaceAnalysis::Zebra { stripes: 9.0, light: None });
}

/// The light line: the light as given, or beside the visible bodies, where it stays.
#[test]
fn zebra_light_line_takes_its_place_from_the_model_and_keeps_it() {
    use solidcraft_viewport::AnalysisMode;
    let mut s = crate::session();
    let zebra = |s: &mut Session, params: serde_json::Value| {
        let reply = s.execute("inspect.zebra", &params).unwrap()["analysis"].clone();
        assert_eq!(serde_json::to_value(&s.status_items()[0].setting).unwrap(), reply, "{params}");
        assert_eq!(s.active_analysis(), Some("inspect.zebra"));
        reply
    };
    let shown = |direction: [f64; 3], at: [f64; 3], width: f64| json!({"type":"zebra","stripes":1.0,"pattern":"light_line","light":{"direction":direction,"at":at,"width_mm":width}});
    assert_eq!(zebra(&mut s, json!({"pattern": "light_line"})), shown([0.0, 0.0, 1.0], [0.0, -100.0, 0.0], 5.0), "an empty design");

    // A box from the origin to (12, 16, 21), which is 29 across: its middle is (6, 8, 10.5).
    s.execute("solid.box", &json!({"length": 12, "width": 16, "height": 21})).unwrap();
    s.execute("solid.box", &json!({"length": 500, "width": 5, "height": 5, "operation": "new", "center": [900, 0, 0], "body_name": "Far"})).unwrap();
    s.execute("browser.visibility", &json!({"items": ["Far"], "visible": false})).unwrap();
    let undo = s.undo.len();
    let (front, above) = ([6.0, -21.0, 10.5], [6.0, 8.0, 39.5]);
    for (light, direction, at) in [
        (json!(null), [0.0, 0.0, 1.0], front),
        (json!({"direction": "X"}), [1.0, 0.0, 0.0], above),
        (json!({"direction": [0, 7, 0]}), [0.0, 1.0, 0.0], above),
        (json!({"direction": [0, 3, 4]}), [0.0, 0.6, 0.8], front),
        (json!({"direction": [0, 4, 3]}), [0.0, 0.8, 0.6], above),
    ] {
        let reply = zebra(&mut s, json!({"pattern": "light_line", "light": light}));
        let near = |key: &str, want: &[f64]| {
            let got = reply["light"][key].as_array().cloned().unwrap_or_else(|| vec![reply["light"][key].clone()]);
            got.len() == want.len() && got.iter().zip(want).all(|(a, w)| (a.as_f64().unwrap() - w).abs() < 1e-9)
        };
        assert!(near("direction", &direction) && near("at", &at) && near("width_mm", &[1.45]), "{light}: {reply}");
    }
    // The drawn band has the same light, and an edit of the model leaves it there.
    let place = zebra(&mut s, json!({"pattern": "light_line", "stripes": 1, "light": {"direction": "X"}}));
    let drawn = s.analysis_mode();
    let Some(AnalysisMode::LightLine { direction, through, width }) = drawn else { panic!("{drawn:?}") };
    let near = <[f64; 3]>::from(through).iter().zip(above).all(|(a, w)| (a - w).abs() < 1e-9) && (width - 1.45).abs() < 1e-9;
    assert!(direction == cad_values::Vec3::X && near, "{drawn:?}");
    assert_eq!(s.undo.len(), undo, "a view setting makes no undo step");
    s.execute("solid.box", &json!({"length": 90, "width": 90, "height": 90, "operation": "new"})).unwrap();
    assert_eq!(s.analysis_mode(), drawn);
    assert_eq!(serde_json::to_value(&s.status_items()[0].setting).unwrap(), place);
    let kept: SurfaceAnalysis = serde_json::from_value(serde_json::to_value(s.analysis).unwrap()).unwrap();
    assert_eq!(Some(kept), s.analysis, "a view's saved state reads back");

    // The light as given: the point in mm, the width in the design's unit or as an expression.
    let given = json!({"direction": "Y", "at": {"x": 1, "y": 2, "z": 50}, "width": 3});
    assert_eq!(zebra(&mut s, json!({"pattern": "light_line", "light": given})), shown([0.0, 1.0, 0.0], [1.0, 2.0, 50.0], 3.0));
    s.execute("document.units", &json!({"units": "in"})).unwrap();
    let inch = zebra(&mut s, json!({"pattern": "light_line", "light": given}));
    assert!((inch["light"]["width_mm"].as_f64().unwrap() - 76.2).abs() < 1e-9 && inch["light"]["at"] == json!([1.0, 2.0, 50.0]), "{inch}");
    let text = json!({"direction": "Y", "at": [1, 2, 50], "width": "2 cm / 4"});
    assert_eq!(zebra(&mut s, json!({"pattern": "light_line", "light": text}))["light"]["width_mm"], json!(5.0));
}

/// The light line Zebra finds for itself is one it takes when it is given back, on a model of any
/// size: past 2e7 mm across, a twentieth of that is wider than a band may be.
#[test]
fn zebra_takes_back_the_light_line_it_found() {
    for (apart, width) in [(3e6, 1.5e5), (3e7, 5e5)] {
        let mut s = crate::session();
        // One box is at most 1e7 mm across, so the model's size is the way between two of them.
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "operation": "new", "center": [apart, 0, 0]})).unwrap();
        let found = s.execute("inspect.zebra", &json!({"pattern": "light_line"})).unwrap()["analysis"].clone();
        let light = &found["light"];
        // The boxes' own size adds less than 20 mm to the way between them, so under 1 mm here.
        assert!((light["width_mm"].as_f64().unwrap() - width).abs() < 1.0, "{apart}: {found}");
        let given = json!({"direction": light["direction"], "at": light["at"], "width": format!("{} mm", light["width_mm"])});
        let again = s.execute("inspect.zebra", &json!({"pattern": "light_line", "light": given})).unwrap()["analysis"].clone();
        assert_eq!(again, found, "{apart}");
    }
}

/// What Zebra can't show is refused by name in every checking mode, and the analysis that is on
/// stays on.
#[test]
fn zebra_refuses_a_pattern_or_light_it_does_not_have() {
    let cases = [
        (json!({"pattern": "highlight"}), "`pattern`"),
        (json!({"pattern": 3}), "`pattern`"),
        (json!({"light": {"direction": "Z"}}), "`light` needs `pattern`"),
        (json!({"pattern": "reflection", "light": {"direction": "Z"}}), "`light` needs `pattern`"),
        (json!({"pattern": "isophote", "light": {}}), "`light.direction` is required"),
        (json!({"pattern": "isophote", "light": [0, 0, 1]}), "`light` must be an object"),
        (json!({"pattern": "isophote", "light": "Z"}), "`light` must be an object"),
        (json!({"pattern": "isophote", "light": {"direction": [0, 0, 0]}}), "`light.direction` must be"),
        (json!({"pattern": "isophote", "light": {"direction": [0, 0, 1e300]}}), "`light.direction` must be"),
        (json!({"pattern": "isophote", "light": {"direction": [0, 1]}}), "`light.direction` must be"),
        (json!({"pattern": "isophote", "light": {"direction": [0, null, 1]}}), "`light.direction` must be"),
        (json!({"pattern": "isophote", "light": {"direction": "W"}}), "`light.direction` must be"),
        (json!({"pattern": "isophote", "light": {"direction": "Z", "size": 2}}), "unknown field `size`"),
        (json!({"pattern": "isophote", "light": {"direction": "Z", "at": [0, 50, 0]}}), "`light.at` and `light.width` need `pattern`"),
        (json!({"pattern": "isophote", "light": {"direction": "Z", "width": 2}}), "`light.at` and `light.width` need `pattern`"),
        (json!({"pattern": "light_line", "stripes": 12}), "`stripes` must be 1 with"),
        (json!({"pattern": "light_line", "light": {"at": [0, 50, 0]}}), "`light.direction` is required"),
        (json!({"pattern": "light_line", "light": {"direction": [0, 0, 0]}}), "`light.direction` must be"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "at": [0, 50]}}), "`light.at` must be a point"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "at": [0, 1e300, 0]}}), "`light.at` must be a point"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": 0}}), "`light.width` must be more than 0"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": "-2 mm"}}), "`light.width` must be more than 0"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": "1e8 mm"}}), "`light.width` must be more than 0"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": 1e300}}), "`light.width` must be a number"),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": "wide"}}), "light.width: "),
        (json!({"pattern": "light_line", "light": {"direction": "Z", "width": [2]}}), "`light.width` must be"),
    ];
    for check in ParamCheck::ALL {
        let mut s = crate::session();
        s.param_check = check;
        s.execute("inspect.zebra", &json!({"stripes": 7})).unwrap();
        for (params, words) in &cases {
            let error = s.execute("inspect.zebra", params).unwrap_err().to_string();
            assert!(error.contains(words), "{check:?} {params}: {error}");
            assert_eq!(s.analysis, Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None }), "{check:?} {params}");
        }
    }
}

#[test]
fn overhang_contracts_expose_angles_tolerance_and_scope() {
    assert_keys(input_schema_for::<OverhangParams>(), &["angle", "angle_tolerance_deg", "clear", "direction"]);
    assert_keys(input_schema_for::<OverhangReportParams>(), &["angle", "angle_tolerance_deg", "body", "direction"]);
}

#[test]
fn overhang_is_a_view_analysis_with_editable_settings() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 12, "width": 10, "height": 8})).unwrap();
    let model_revision = s.model_revision();
    let undo = s.undo.len();

    let default = s.execute("inspect.overhang", &json!({})).unwrap();
    assert_eq!(default["analysis"], json!({"type":"overhang","direction":[0.0,0.0,1.0],"angle":45.0,"angle_tolerance_deg":0.0}));
    assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], "inspect.overhang");

    let axis = s.execute("inspect.overhang", &json!({"direction":"X"})).unwrap();
    assert_eq!(axis["analysis"]["direction"], json!([1.0, 0.0, 0.0]));

    let changed = s.execute("inspect.overhang", &json!({"direction":{"x":0,"y":-4,"z":0},"angle":45,"angle_tolerance_deg":0.05})).unwrap();
    assert_eq!(changed["analysis"], json!({"type":"overhang","direction":[0.0,-1.0,0.0],"angle":45.0,"angle_tolerance_deg":0.05}));
    let items = s.status_items();
    let [item] = items.as_slice() else { panic!("expected one analysis status item, got {items:?}") };
    assert_eq!(item.setting, StatusSetting::Overhang { direction: [0.0, -1.0, 0.0], angle_deg: 45.0, angle_tolerance_deg: 0.05 });
    let Some(solidcraft_viewport::AnalysisMode::Overhang { angle, .. }) = s.analysis_mode() else { panic!("expected shading") };
    assert!((angle - 45.05).abs() < 1e-12);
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
    let mut s = crate::session();
    s.execute("inspect.overhang", &json!({"angle":0})).unwrap();
    let before = s.analysis;
    for params in [
        json!({"direction":[0,0,0]}),
        json!({"direction":[0,1]}),
        json!({"angle":-1}),
        json!({"angle":90.01}),
        json!({"angle":1e12}),
        json!({"angle":"45"}),
        json!({"angle_tolerance_deg":-0.05}),
        json!({"angle_tolerance_deg":91}),
        json!({"clear":"yes"}),
    ] {
        assert!(s.execute("inspect.overhang", &params).is_err(), "accepted {params}");
        assert_eq!(s.analysis, before);
    }
}

#[test]
fn overhang_report_excludes_exact_angle_limits_and_leaves_view_state_alone() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":12,"width":10,"height":8,"body_name":"Seat"})).unwrap();
    s.execute("solid.move", &json!({"bodies":["Seat"],"axis":[1,0,0],"angle":"45 deg","origin":[0,0,0]})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"corner":[0,20,-4],"body_name":"Bed","operation":"new"})).unwrap();
    s.execute("inspect.draft", &json!({})).unwrap();
    let before = (s.analysis, s.model_revision(), s.undo.len());
    for params in [json!({}), json!({"angle":44.96,"angle_tolerance_deg":0.05})] {
        let report = s.execute("inspect.overhang.report", &params).unwrap();
        assert_eq!(report["complete"], true, "{report}");
        assert_eq!(report["face_count"], 0, "{report}");
        assert_eq!(report["total_area_mm2"], 0.0, "{report}");
        assert!(report["steepest_angle_deg"].is_null());
        assert!(report["lowest_point_mm"].is_null());
    }
    let report = s.execute("inspect.overhang.report", &json!({"angle":44})).unwrap();
    assert_eq!(report["complete"], true, "{report}");
    assert_eq!(report["face_count"], 2, "{report}");
    // Two downward faces of the Seat measure 12×10 and 12×8. Both are clear of the Bed.
    // Tilted planes are measured by adaptive quadrature, which accepts a panel once a
    // refinement moves it by at most 1e-10 + 1e-5 of its area, so the sum is good to 1e-5
    // relative (it reads 215.99945 here), not to 1e-6 absolute.
    assert!((report["total_area_mm2"].as_f64().unwrap() - 216.0).abs() <= 216.0 * 1e-5, "{report}");
    assert!((report["steepest_angle_deg"].as_f64().unwrap() - 45.0).abs() < 1e-6, "{report}");
    assert_eq!((s.analysis, s.model_revision(), s.undo.len()), before);
}

#[test]
fn overhang_report_checks_a_countersink_at_its_angle_limit() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":40,"width":40,"height":4,"body_name":"Plate"})).unwrap();
    s.execute("solid.hole", &json!({"position":[20,20,0],"direction":[0,0,1],"diameter":4.5,"type":"countersink","cs_diameter":9,"cs_angle":90}))
        .unwrap();

    for (z, angle) in [(1, 45), (-1, 45), (-1, 44)] {
        let report = s.execute("inspect.overhang.report", &json!({"body":"Plate","direction":[0,0,z],"angle":angle})).unwrap();
        assert_eq!(report["complete"], true, "{report}");
        assert_eq!(report["unchecked"], json!([]), "{report}");
        assert_eq!(report["face_count"], 0, "{report}");
        assert_eq!(report["total_area_mm2"], 0.0, "{report}");
    }

    let report = s.execute("inspect.overhang.report", &json!({"body":"Plate","direction":[0,0,1],"angle":44})).unwrap();
    assert_eq!(report["complete"], true, "{report}");
    assert_eq!(report["unchecked"], json!([]), "{report}");
    assert_eq!(report["face_count"], 1, "{report}");
    // Area of the 45° frustum with mouth radius 4.5 mm and throat radius 2.25 mm,
    // less the 0.0001 mm build-plate band at its mouth.
    let expected = std::f64::consts::PI * std::f64::consts::SQRT_2 * (4.4999_f64.det_powi(2) - 2.25_f64.det_powi(2));
    assert!((report["total_area_mm2"].as_f64().unwrap() - expected).abs() < 0.02, "{report}");
    assert!((report["steepest_angle_deg"].as_f64().unwrap() - 45.0).abs() < 1e-6, "{report}");
}

/// Runs the overhang report of `s` with `params` and checks that every face was checked and `area`
/// mm² of one face counts, or nothing where it is 0. The area is a numerical estimate.
fn check_overhang(what: &str, s: &mut Session, params: serde_json::Value, area: f64) {
    let report = s.execute("inspect.overhang.report", &params).unwrap();
    assert_eq!((&report["complete"], &report["unchecked"]), (&json!(true), &json!([])), "{what}: {report}");
    assert_eq!(report["face_count"], u32::from(area > 0.0), "{what}: {report}");
    let total = report["total_area_mm2"].as_f64().unwrap();
    assert!((total - area).abs() <= 5e-4 * area, "{what}: wanted {area}: {report}");
}

/// #41974: a chamfer or countersink exactly at the limit doesn't count, whatever its size and
/// wherever it is. Its cone's angle is known only up to the rounding of its rims, more the narrower
/// it is beside them: of these 57 chamfers, 26 were left unchecked and 6 had a part of them counted.
#[test]
fn overhang_report_leaves_out_chamfers_and_countersinks_at_the_limit_at_every_size() {
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let chamfered = |radius: f64, distance: f64, x: f64| {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 10, "base": [x, 0, 0], "body_name": "Pin"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[x + radius, 0, 0]], "distance": distance}));
        s
    };
    for distance in [0.5, 1.0, 1.5] {
        for radius in 2..=20 {
            let radius = f64::from(radius);
            let what = format!("radius {radius}, chamfer {distance}");
            let mut s = chamfered(radius, distance, 0.0);
            check_overhang(&what, &mut s, json!({"angle_tolerance_deg": 0}), 0.0);
            // One degree lower it counts, but for the 0.0001 mm above the plate.
            let rims = radius.det_powi(2) - (radius - distance + 0.0001).det_powi(2);
            check_overhang(&what, &mut s, json!({"angle": 44}), std::f64::consts::PI * std::f64::consts::SQRT_2 * rims);
        }
    }
    for (radius, distance, x) in [(5.0, 1.0, 1000.0), (9.0, 1.0, 1000.0), (10.0, 0.5, -1000.0), (100.0, 0.05, 0.0)] {
        let mut s = chamfered(radius, distance, x);
        check_overhang(&format!("radius {radius}, chamfer {distance} at x = {x}"), &mut s, json!({}), 0.0);
    }
    for factor in [0.1, 0.5, 2.0, 4.0, 10.0] {
        let mut s = chamfered(5.0, 1.0, 0.0);
        run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "factor": factor}));
        check_overhang(&format!("scaled by {factor}"), &mut s, json!({}), 0.0);
    }
    for mouth in [5.5, 6.0, 7.0, 8.0, 8.5, 9.0, 10.0, 11.5] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4, "body_name": "Plate"}));
        let sink =
            json!({"position": [20, 20, 0], "direction": [0, 0, 1], "diameter": 4.5, "type": "countersink", "cs_diameter": mouth, "cs_angle": 90});
        run(&mut s, "solid.hole", sink);
        check_overhang(&format!("countersink {mouth}"), &mut s, json!({}), 0.0);
    }
}

/// A cone past the limit by as little as anyone would ask for still counts, all of it, and one that
/// only leans up to the limit doesn't (#41974). The wall of a frustum on its small end, 10 mm across
/// at the foot, overhangs by the angle its side leans out; the foot is on the plate.
#[test]
fn overhang_report_counts_a_cone_a_thousandth_of_a_degree_past_the_limit() {
    let pi = std::f64::consts::PI;
    let frustum = |lean: f64, height: f64, turned: f64| {
        let mut s = crate::session();
        let top = 5.0 + height * lean.to_radians().det_tan();
        s.execute("solid.cone", &json!({"radius": 5, "top_radius": top, "height": height, "base": [0, 0, 50], "body_name": "Cup"})).unwrap();
        if turned != 0.0 {
            s.execute("solid.move", &json!({"bodies": ["Cup"], "axis": [0, 1, 0], "origin": [0, 0, 50], "angle": format!("{turned} deg")})).unwrap();
        }
        (s, pi * (5.0 + top) * height / lean.to_radians().det_cos())
    };
    for height in [0.5, 0.7, 3.0] {
        for (lean, counts) in [(44.999, false), (45.0, false), (45.001, true), (45.01, true)] {
            let (mut s, wall) = frustum(lean, height, 0.0);
            let area = if counts { wall } else { 0.0 };
            check_overhang(&format!("leaning {lean}, {height} high"), &mut s, json!({"angle_tolerance_deg": 0}), area);
        }
    }
    // Leaning 30° and turned by 15°, its steepest line is at the limit; turned by 20°, past it. The
    // foot has left the plate and counts in both.
    for (turned, faces) in [(15.0, 1), (20.0, 2)] {
        let (mut s, _) = frustum(30.0, 3.0, turned);
        let report = s.execute("inspect.overhang.report", &json!({})).unwrap();
        assert_eq!((&report["complete"], &report["face_count"]), (&json!(true), &json!(faces)), "turned {turned}: {report}");
    }
}

#[test]
fn overhang_report_reads_the_curved_part_of_a_cylinder_and_its_extrema() {
    let mut s = crate::session();
    s.execute("solid.cylinder", &json!({"radius":2,"height":8,"axis":"X","base":[0,0,6],"body_name":"Duct"})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":1,"corner":[0,10,2],"body_name":"Bed","operation":"new"})).unwrap();
    let report = s.execute("inspect.overhang.report", &json!({})).unwrap();
    assert_eq!(report["complete"], true, "{report}");
    assert!((report["plate_level_mm"].as_f64().unwrap() - 2.0).abs() < 1e-6, "{report}");
    // Outward normals past 45° fill 90° of the barrel, a quarter of its lateral area.
    assert!((report["total_area_mm2"].as_f64().unwrap() - 8.0 * std::f64::consts::PI).abs() < 0.025, "{report}");
    assert!((report["steepest_angle_deg"].as_f64().unwrap() - 90.0).abs() < 0.05, "{report}");
    assert!((report["steepest_point_mm"][2].as_f64().unwrap() - 4.0).abs() < 0.01, "{report}");
    assert!((report["lowest_point_mm"][2].as_f64().unwrap() - 4.0).abs() < 0.01, "{report}");
    for face in report["faces"].as_array().unwrap() {
        assert_eq!(face["body"], "Duct");
        assert!(face["area_mm2"].as_f64().unwrap() > 0.0);
        assert!(face["face"].is_u64());
    }
}

#[test]
fn overhang_report_excludes_the_plate_and_keeps_small_raised_faces_separate() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":5,"body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":0.2,"width":10,"height":1,"corner":[0,10,6],"body_name":"Lip","operation":"new"})).unwrap();
    let report = s.execute("inspect.overhang.report", &json!({})).unwrap();
    assert_eq!(report["complete"], true, "{report}");
    assert_eq!(report["face_count"], 1, "{report}");
    let face = &report["faces"][0];
    assert_eq!(face["body"], "Lip");
    assert!((face["area_mm2"].as_f64().unwrap() - 2.0).abs() < 1e-6, "{report}");
    assert!((face["steepest_angle_deg"].as_f64().unwrap() - 90.0).abs() < 1e-6, "{report}");
    assert!((face["lowest_point_mm"][2].as_f64().unwrap() - 6.0).abs() < 1e-6, "{report}");
    let own = s.execute("inspect.overhang.report", &json!({"body":"Lip"})).unwrap();
    assert_eq!(own["complete"], true, "{own}");
    assert_eq!(own["face_count"], 0, "{own}");
    assert!((own["plate_level_mm"].as_f64().unwrap() - 6.0).abs() < 1e-6, "{own}");
}

#[test]
fn overhang_report_with_nothing_overhanging_totals_plain_zero() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":12,"width":10,"height":8})).unwrap();
    for params in [json!({}), json!({"angle":0}), json!({"angle":90})] {
        let report = s.execute("inspect.overhang.report", &params).unwrap();
        assert_eq!(report["face_count"], 0, "{report}");
        // Printed as the agent reads it: `0.0`, not `-0.0`.
        assert_eq!(report["total_area_mm2"].to_string(), "0.0", "{params}: {report}");
    }
}

#[test]
fn overhang_report_refuses_invalid_inputs() {
    let mut s = crate::session();
    for params in
        [json!({"body":"missing"}), json!({"body":1}), json!({"direction":[0,0,0]}), json!({"angle":-1}), json!({"angle_tolerance_deg":-0.05})]
    {
        assert!(s.execute("inspect.overhang.report", &params).is_err(), "accepted {params}");
    }
}

#[test]
fn overhang_report_marks_a_mesh_as_unchecked() {
    let mut doc = solidcraft_doc::Document::default();
    let mesh = solidcraft_doc::MeshData {
        name: "Mesh".into(),
        positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into(),
        triangles: vec![0, 1, 2].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(solidcraft_doc::FeatureKind::MeshImport { file: "triangle.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = crate::session_new(doc);
    let report = s.execute("inspect.overhang.report", &json!({})).unwrap();
    assert_eq!(report["complete"], false, "{report}");
    assert_eq!(report["faces"], json!([]), "{report}");
    assert_eq!(report["unchecked"][0]["body"], "Mesh");
    assert!(report["unchecked"][0]["face"].is_null());
}

/// The view analyses are one group: turning one on turns the one on before off, and
/// `inspect.analysis` names the one on and turns it off.
#[test]
fn one_view_analysis_is_on_at_a_time() {
    let mut s = crate::session();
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
