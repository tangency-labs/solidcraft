use std::fmt::Write as _;

use cad_geom::plane_geom::PlaneGeom;
use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;

use crate::Session;
use crate::schema::bearing_seats::{Applied, Apply, Fit, Report, ReportParams};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn contract<T: schemars::JsonSchema>(reply: &Value) {
    let schema = output_schema_for::<T>();
    let node = schema.as_value();
    assert!(reply.get("param_warnings").is_none());
    assert!(conforms(node, node, reply), "{reply} doesn't match {node}");
}

#[test]
fn command_inputs_cover_the_selection_and_the_review() {
    assert!(crate::control_pending::command_reads_only("scan.fit"));
    assert!(crate::control_pending::command_reads_only("scan.fit_report"));
    assert!(!crate::control_pending::command_reads_only("scan.fit_apply"));
    assert_keys(
        input_schema_for::<Fit>(),
        &["cloud", "equal_size", "exclude", "midpoint", "nominal_diameter_mm", "plane", "relation", "seats", "tolerance_mm"],
    );
    assert_keys(input_schema_for::<Apply>(), &["accept_weak", "fit", "preview", "refit"]);
    assert_keys(input_schema_for::<ReportParams>(), &["sketch"]);
}

fn plate(span: f64) -> (tempfile::TempDir, Session, Value) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("plate.xyz");
    let mut xyz = String::new();
    for x in [4, 20, 36] {
        for y in [4, 12, 20] {
            writeln!(xyz, "{x} {y} 10").unwrap();
        }
    }
    for (r, z) in [(3.02, 2), (3.04, 8)] {
        for j in 0..24 {
            let (s, c) = cad_geom::det::sin_cos((span * j as f64 / 23.0).to_radians());
            writeln!(xyz, "{} {} {z}", 12. + r * c, 12. + r * s).unwrap();
        }
    }
    std::fs::write(&path, xyz).unwrap();
    let mut session = session_at(ParamCheck::Warn);
    let cloud = session.execute("pointcloud.insert", &json!({"path":path,"units":"mm"})).unwrap();
    let fit = json!({"cloud":cloud["cloud"],"plane":(0..9).collect::<Vec<_>>(),
        "seats":[(9..33).collect::<Vec<_>>(),(33..57).collect::<Vec<_>>()],
        "tolerance_mm":0.03,"equal_size":true,"nominal_diameter_mm":6.0});
    (directory, session, fit)
}

#[test]
fn preview_then_apply_edit_undo_and_reopen() {
    let (_dir, mut session, fit) = plate(345.);
    let preview = session.execute("scan.fit", &fit).unwrap();
    contract::<Report>(&preview);
    assert!(session.doc.features.is_empty());
    assert_eq!(preview["constrained"]["within_tolerance"], 57);
    assert_eq!(preview["nominal"]["within_tolerance"], 33);
    assert_eq!(preview["seats"][1]["nominal"]["errors"]["within_tolerance"], 0);
    assert!(preview["seats"][1]["nominal"]["errors"]["worst"][0]["index"].as_u64().unwrap() >= 33);
    assert!((preview["nominal"]["max_abs_mm"].as_f64().unwrap() - 0.04).abs() < 2e-6);
    assert!((preview["constrained"]["max_abs_mm"].as_f64().unwrap() - 0.01).abs() < 2e-6);
    assert!(!preview["weak"].as_bool().unwrap());
    assert!(preview["possible_taper_half_angle_deg"].is_number());
    let applied = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":preview["preview"]})).unwrap();
    contract::<Applied>(&applied);
    assert_eq!(session.doc.features.len(), 3);
    let sketch = applied["sketch"].as_u64().unwrap();
    let key = json!({"sketch":sketch});
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(session.doc.features.is_empty() && session.doc.scan_fits.is_empty());
    session.execute("edit.redo", &json!({})).unwrap();
    let bytes = solidcraft_io::write_design_container(&session.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    let report = reopened.execute("scan.fit_report", &key).unwrap();
    contract::<Applied>(&report);
    assert_eq!(report["report"]["nominal"]["within_tolerance"], 33);
    assert_eq!(report["stale_source"], false);
    assert_eq!(report["geometry_changed"], false);
    let old = reopened.doc.features.clone();
    let param = &applied["diameter_parameters"][0];
    reopened.execute("parameters.change", &json!({"name":param,"expression":"6.1 mm"})).unwrap();
    let state = reopened.model.state();
    let solved = state.sketch(sketch).unwrap();
    assert!((solved.sketch.radius(0).unwrap() - 3.05).abs() < 1e-6);
    let centre = solved.plane.to_world(solved.sketch.center(0).unwrap());
    assert!((centre.x - 12.).abs() < 1e-5 && (centre.y - 12.).abs() < 1e-5 && (centre.z - 10.).abs() < 1e-5);
    assert_eq!(reopened.doc.features[0].kind, old[0].kind);
    assert_eq!(reopened.doc.features[2].kind, old[2].kind);
    assert_eq!(reopened.execute("scan.fit_report", &key).unwrap()["geometry_changed"], true);
    assert_eq!(reopened.doc.param(param.as_str().unwrap()).unwrap().expr, "6.1 mm");
    assert!(matches!(reopened.doc.features[1].kind, FeatureKind::Sketch { .. }));
    let refit = json!({"preview":preview["preview"],"fit":fit,"refit":sketch});
    assert!(reopened.execute("scan.fit_apply", &refit).is_err());
    reopened.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(reopened.execute("scan.fit_report", &key).unwrap()["geometry_changed"], false);
}

#[test]
fn same_row_count_after_reload_requires_a_new_preview_and_explicit_refit() {
    let (dir, mut session, fit) = plate(345.);
    let preview = session.execute("scan.fit", &fit).unwrap();
    let applied = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":preview["preview"]})).unwrap();
    let old = session.doc.features.clone();
    let key = json!({"sketch":applied["sketch"]});
    let path = dir.path().join("plate.xyz");
    let xyz = std::fs::read_to_string(&path).unwrap();
    let moved = xyz
        .lines()
        .map(|line| {
            let (x, rest) = line.split_once(' ').unwrap();
            format!("{} {rest}\n", x.parse::<f64>().unwrap() + 2.)
        })
        .collect::<String>();
    std::fs::write(path, moved).unwrap();
    session.execute("pointcloud.reload", &json!({"cloud":fit["cloud"]})).unwrap();
    assert_eq!(session.doc.features, old);
    assert_eq!(session.execute("scan.fit_report", &key).unwrap()["stale_source"], true);
    let mut request = json!({"fit":fit,"refit":applied["sketch"],"preview":preview["preview"]});
    assert!(session.execute("scan.fit_apply", &request).is_err());
    let next = session.execute("scan.fit", &fit).unwrap();
    request["preview"] = next["preview"].clone();
    let saved = session.execute("scan.fit_apply", &request).unwrap();
    assert_eq!(saved["sketch"], applied["sketch"]);
    assert_eq!(saved["axes"], applied["axes"]);
    assert_eq!(saved["diameter_parameters"], applied["diameter_parameters"]);
    assert_ne!(session.doc.features[0].kind, old[0].kind);
    assert_eq!(session.execute("scan.fit_report", &key).unwrap()["stale_source"], false);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.doc.features, old);
    assert_eq!(session.execute("scan.fit_report", &key).unwrap()["stale_source"], true);
}

// Twelve datum points followed by a full radius-3 ring in the XZ plane
// (strip) or on the 45 degree face y = z (refit).
fn one_seat(noise: Option<f64>) -> String {
    let mut xyz = String::new();
    for x in [-20, 0, 20] {
        if let Some(delta) = noise {
            for y in [-8.0_f64, -4.0, 4.0, 8.0] {
                writeln!(xyz, "{x} {y} {}", y + delta * y.signum()).unwrap();
            }
        } else {
            for (y, z) in [(0.01, 0.), (-0.01, 0.), (0., 0.01), (0., -0.01)] {
                writeln!(xyz, "{x} {y} {z}").unwrap();
            }
        }
    }
    for j in 0..24 {
        let (s, c) = cad_geom::det::sin_cos((15.0 * j as f64).to_radians());
        let a = 3.0 * s * std::f64::consts::FRAC_1_SQRT_2;
        let (y, z) = if noise.is_some() { (a, a) } else { (0., 3.0 * s) };
        writeln!(xyz, "{} {y} {z}", 3.0 * c).unwrap();
    }
    xyz
}

fn insert_one_seat(session: &mut Session, path: &std::path::Path, noise: Option<f64>) -> Value {
    std::fs::write(path, one_seat(noise)).unwrap();
    let cloud = session.execute("pointcloud.insert", &json!({"path":path,"units":"mm"})).unwrap();
    json!({"cloud":cloud["cloud"],"plane":(0..12).collect::<Vec<_>>(),
        "seats":[(12..36).collect::<Vec<_>>()],"tolerance_mm":0.03})
}

#[test]
fn narrow_datum_requires_acknowledgment_even_with_a_complete_ring() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = session_at(ParamCheck::Warn);
    let fit = insert_one_seat(&mut session, &dir.path().join("strip.xyz"), None);
    let report = session.execute("scan.fit", &fit).unwrap();
    assert_eq!(report["datum_errors"]["within_tolerance"], 12);
    assert_eq!(report["seats"][0]["weak"], false);
    assert_eq!(report["weak"], true);
    assert!(report["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("datum strip")));
    let mut request = json!({"fit":fit,"preview":report["preview"]});
    assert!(session.execute("scan.fit_apply", &request).unwrap_err().to_string().contains("accept_weak"));
    assert!(session.doc.features.is_empty() && session.doc.scan_fits.is_empty());
    request["accept_weak"] = json!(true);
    let saved = session.execute("scan.fit_apply", &request).unwrap();
    assert_eq!(saved["report"]["weak"], true);
}

#[test]
fn refitting_a_noisy_angled_face_keeps_the_accepted_side() {
    use cad_geom::vec_geom::Vec3Geom;
    use cad_values::Vec3;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tilted.xyz");
    let mut session = session_at(ParamCheck::Warn);
    let fit = insert_one_seat(&mut session, &path, Some(-0.01));
    let preview = session.execute("scan.fit", &fit).unwrap();
    let first = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":preview["preview"]})).unwrap();
    let old: Applied = serde_json::from_value(first).unwrap();
    let original = session.model.state().sketch(old.sketch).unwrap().plane.normal();

    std::fs::write(path, one_seat(Some(0.01))).unwrap();
    session.execute("pointcloud.reload", &json!({"cloud":fit["cloud"]})).unwrap();
    let next = session.execute("scan.fit", &fit).unwrap();
    let result = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":next["preview"],"refit":old.sketch})).unwrap();
    let new: Applied = serde_json::from_value(result).unwrap();
    assert_eq!((new.datum, new.sketch, new.axes), (old.datum, old.sketch, old.axes));
    let plane = session.model.state().sketch(new.sketch).unwrap().plane;
    let normal = plane.normal();
    assert!(original.dot(normal) > 0.99999);
    assert!(original.dot(normal) < 1.0 - 1e-8, "the refit must follow the changed slope");
    assert!(normal.dot(new.report.datum_normal) > 1.0 - 1e-12);
    assert!(normal.dot(new.report.seats[0].constrained.axis) > 1.0 - 1e-12);
    for sample in new.report.datum_errors.worst {
        assert!((plane.height(Vec3::from(sample.point_mm)) - sample.error_mm).abs() < 1e-10);
    }
}

#[test]
fn short_arcs_stay_weak_and_exclusions_are_explicit() {
    let (_dir, mut session, mut fit) = plate(30.);
    fit["exclude"] = json!([10]);
    let report = session.execute("scan.fit", &fit).unwrap();
    assert_eq!(report["weak"], true);
    assert_eq!(report["constrained"]["samples"], 56);
    assert_eq!(report["seats"][0]["excluded"], json!([10]));
    let mut request = json!({"fit":fit,"preview":report["preview"]});
    assert!(session.execute("scan.fit_apply", &request).is_err());
    assert!(session.doc.features.is_empty());
    request["accept_weak"] = json!(true);
    let saved = session.execute("scan.fit_apply", &request).unwrap();
    assert_eq!(saved["report"]["weak"], true);
    for value in
        [json!([999]), json!([10, 10]), json!([9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32])]
    {
        fit["exclude"] = value;
        assert!(session.execute("scan.fit", &fit).is_err());
    }
    fit["exclude"] = json!([]);
    fit["midpoint"] = json!([1, 2, 3]);
    assert!(session.execute("scan.fit", &fit).is_err());
    fit["midpoint"] = Value::Null;
    fit["seats"][0][0] = json!(0);
    assert!(session.execute("scan.fit", &fit).is_err());
}

#[test]
fn two_radii_share_the_actual_centre_and_follow_the_reviewed_placement() {
    let (_dir, mut session, mut fit) = plate(345.);
    fit["nominal_diameter_mm"] = Value::Null;
    fit["equal_size"] = json!(false);
    let before = session.execute("scan.fit", &fit).unwrap();
    session.execute("pointcloud.edit", &json!({"cloud":fit["cloud"],"matrix":[1,0,0,3,0,1,0,4,0,0,1,5]})).unwrap();
    assert!(session.execute("scan.fit_apply", &json!({"fit":fit,"preview":before["preview"]})).is_err());
    let preview = session.execute("scan.fit", &fit).unwrap();
    let saved = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":preview["preview"]})).unwrap();
    assert_eq!(saved["axes"].as_array().unwrap().len(), 1);
    assert_eq!(saved["diameter_parameters"].as_array().unwrap().len(), 2);
    let state = session.model.state();
    let solved = state.sketch(saved["sketch"].as_u64().unwrap()).unwrap();
    for (i, r) in [3.02, 3.04].into_iter().enumerate() {
        let centre = solved.plane.to_world(solved.sketch.center(i).unwrap());
        assert!((centre.x - 15.).abs() < 1e-5 && (centre.y - 16.).abs() < 1e-5 && (centre.z - 15.).abs() < 1e-5);
        assert!((solved.sketch.radius(i).unwrap() - r).abs() < 1e-5);
    }
    session.execute("pointcloud.delete", &json!({"cloud":fit["cloud"]})).unwrap();
    let report = session.execute("scan.fit_report", &json!({"sketch":saved["sketch"]})).unwrap();
    assert_eq!(report["stale_source"], true);
    assert_eq!(report["geometry_changed"], false);
}

#[test]
fn two_separate_axes_keep_equal_sizes_after_editing() {
    let (dir, mut session, mut fit) = plate(345.);
    let path = dir.path().join("plate.xyz");
    let xyz = std::fs::read_to_string(&path).unwrap();
    let split = xyz
        .lines()
        .enumerate()
        .map(|(i, line)| {
            if i < 33 {
                return format!("{line}\n");
            }
            let (x, rest) = line.split_once(' ').unwrap();
            format!("{} {rest}\n", x.parse::<f64>().unwrap() + 16.)
        })
        .collect::<String>();
    std::fs::write(path, split).unwrap();
    session.execute("pointcloud.reload", &json!({"cloud":fit["cloud"]})).unwrap();
    fit["relation"] = json!("parallel");
    let separate = session.execute("scan.fit", &fit).unwrap();
    assert!((separate["seats"][1]["constrained"]["origin_mm"][0].as_f64().unwrap() - 28.).abs() < 1e-5);
    fit["relation"] = json!("symmetric");
    fit["midpoint"] = json!([20.1, 12., 10.]);
    let preview = session.execute("scan.fit", &fit).unwrap();
    let saved = session.execute("scan.fit_apply", &json!({"fit":fit,"preview":preview["preview"]})).unwrap();
    assert_eq!(saved["axes"].as_array().unwrap().len(), 2);
    assert_eq!(saved["diameter_parameters"].as_array().unwrap().len(), 1);
    session.execute("parameters.change", &json!({"name":saved["diameter_parameters"][0],"expression":"7 mm"})).unwrap();
    let state = session.model.state();
    let solved = state.sketch(saved["sketch"].as_u64().unwrap()).unwrap();
    let mut x = 0.;
    for i in [0, 1] {
        x += solved.plane.to_world(solved.sketch.center(i).unwrap()).x;
        assert!((solved.sketch.radius(i).unwrap() - 3.5).abs() < 1e-6);
    }
    assert!((x - 40.2).abs() < 1e-6);
}

#[test]
fn tilted_second_section_reports_the_cost_of_the_datum_and_keeps_the_outlier() {
    let (dir, mut session, mut fit) = plate(345.);
    let path = dir.path().join("plate.xyz");
    let xyz = std::fs::read_to_string(&path).unwrap();
    let mut xyz = xyz.lines().take(33).map(|row| format!("{row}\n")).collect::<String>();
    let (sin, cos) = cad_geom::det::sin_cos(0.2);
    for j in 0..24 {
        let (s, c) = cad_geom::det::sin_cos((15.0 * j as f64).to_radians());
        writeln!(xyz, "{} {} {}", 12. + 3.04 * c * cos, 12. + 3.04 * s, 8. + 3.04 * c * sin).unwrap();
    }
    writeln!(xyz, "{} 12 {}", 12. + 4. * cos, 8. + 4. * sin).unwrap();
    std::fs::write(path, xyz).unwrap();
    session.execute("pointcloud.reload", &json!({"cloud":fit["cloud"]})).unwrap();
    fit["seats"][1].as_array_mut().unwrap().push(json!(57));
    let noisy = session.execute("scan.fit", &fit).unwrap();
    let second = &noisy["seats"][1];
    assert_eq!(second["weak"], true);
    assert_eq!(second["measured"]["errors"]["worst"][0]["index"], 57);
    assert_eq!(second["measured"]["errors"]["samples"], 25);
    fit["exclude"] = json!([57]);
    let clean = session.execute("scan.fit", &fit).unwrap();
    let second = &clean["seats"][1];
    assert_eq!(second["excluded"], json!([57]));
    assert!((second["tilt_deg"].as_f64().unwrap() - 0.2_f64.to_degrees()).abs() < 1e-4);
    assert!(second["measured"]["errors"]["rms_mm"].as_f64().unwrap() < 1e-5);
    assert!(second["perpendicular"]["errors"]["rms_mm"].as_f64().unwrap() > 0.01);
    assert!(clean["seats"][0]["constrained"]["errors"]["rms_mm"].as_f64().unwrap() > 0.001);
}
