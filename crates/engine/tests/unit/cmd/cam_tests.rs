//! `solid.cam`: analytical B-rep volumes, roller-follower offset accuracy, lever radius / pressure
//! angle verification across all four lift laws, C0/C1 continuity, undercutting refusal, and
//! hostile parameter safety (#24700).

use solidcraft_math::det::DetMath;
use std::f64::consts::PI;

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

#[test]
fn pure_dwell_roller_cam_matches_exact_cylinder_and_bore_volume() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "solid.cam",
        json!({
            "base_radius": 20.0,
            "roller_radius": 6.0,
            "thickness": 10.0,
            "bore_diameter": 10.0,
            "name": "DwellCam",
            "stages": [
                {"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}
            ]
        }),
    );
    assert_eq!(r["body"], "DwellCam");
    assert_eq!(r["c0_continuous"], true);
    assert_eq!(r["c1_continuous"], true);
    assert_eq!(r["profile_curves"], 1);
    assert!(r["max_lever_radius"].as_f64().unwrap().abs() < 1e-12);
    assert!(r["max_pressure_angle_deg"].as_f64().unwrap().abs() < 1e-12);
    assert!((r["min_curvature_radius"].as_f64().unwrap() - 26.0).abs() < 1e-9);

    // Exact cylinder minus coaxial bore: pi * (20^2 - 5^2) * 10 = 3750 * pi mm^3.
    let expected_vol = PI * (20.0_f64.det_powi(2) - 5.0_f64.det_powi(2)) * 10.0;
    let vol = r["volume_mm3"].as_f64().unwrap();
    assert!((vol - expected_vol).abs() / expected_vol < 1e-3, "measured volume {vol} vs exact {expected_vol}");

    // One undo removes the entire cam cleanly.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies.is_empty());
}

#[test]
fn harmonic_cam_extrude_matches_analytical_polar_area_and_kinematics() {
    let mut s = Session::default();
    let r0 = 25.0_f64;
    let h = 10.0_f64;
    let t = 8.0_f64;
    let r = run(
        &mut s,
        "solid.cam",
        json!({
            "base_radius": r0,
            "roller_radius": 0.0,
            "thickness": t,
            "fit_tolerance": 0.005,
            "stages": [
                {"law": "dwell", "sweep_deg": 90.0, "end_lift": 0.0},
                {"law": "harmonic", "sweep_deg": 90.0, "end_lift": h},
                {"law": "dwell", "sweep_deg": 90.0, "end_lift": h},
                {"law": "harmonic", "sweep_deg": 90.0, "end_lift": 0.0}
            ]
        }),
    );
    assert_eq!(r["c0_continuous"], true);
    assert_eq!(r["c1_continuous"], true);
    assert_eq!(r["profile_curves"], 1);
    assert!(r["fit_deviation_mm"].as_f64().unwrap() <= 0.005);

    // Peak lever radius for harmonic rise h=10 over beta=pi/2 is pi*h/(2*beta) = 10.0 mm/rad.
    let lever = r["max_lever_radius"].as_f64().unwrap();
    assert!((lever - 10.0).abs() < 1e-3, "got max_lever_radius={lever}");

    // Exact polar area integral:
    // A = (pi/4) * [r0^2 + (r0+h)^2 + 2*((r0 + h/2)^2 + h^2/8)].
    let a = r0 + 0.5 * h;
    let exact_area = 0.25 * PI * (r0 * r0 + (r0 + h).det_powi(2) + 2.0 * (a * a + h * h / 8.0));
    let expected_vol = exact_area * t;
    let vol = r["volume_mm3"].as_f64().unwrap();
    assert!((vol - expected_vol).abs() / expected_vol < 2e-3, "measured volume {vol} vs exact {expected_vol}");
}

#[test]
fn cycloidal_roller_cam_on_xz_plane_with_bore_succeeds_and_reports_kinematics() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "solid.cam",
        json!({
            "base_radius": 30.0,
            "roller_radius": 5.0,
            "thickness": 12.0,
            "bore_diameter": 12.0,
            "plane": "XZ",
            "offset": 15.0,
            "name": "ValveCam",
            "stages": [
                {"law": "cycloidal", "sweep_deg": 90.0, "end_lift": 12.0},
                {"law": "dwell", "sweep_deg": 90.0, "end_lift": 12.0},
                {"law": "cycloidal", "sweep_deg": 90.0, "end_lift": 0.0},
                {"law": "dwell", "sweep_deg": 90.0, "end_lift": 0.0}
            ]
        }),
    );
    assert_eq!(r["body"], "ValveCam");
    assert_eq!(r["c1_continuous"], true);
    let want_lever = 2.0 * 12.0 / (PI / 2.0);
    assert!((r["max_lever_radius"].as_f64().unwrap() - want_lever).abs() < 1e-3);
    // Must be a valid solid between base-circle-less-bore and max-radius-less-bore cylinder volumes.
    let vol = r["volume_mm3"].as_f64().unwrap();
    let min_vol = PI * (30.0_f64.det_powi(2) - 6.0_f64.det_powi(2)) * 12.0;
    let max_vol = PI * (42.0_f64.det_powi(2) - 6.0_f64.det_powi(2)) * 12.0;
    assert!(vol > min_vol && vol < max_vol, "vol {vol} not in ({min_vol}, {max_vol})");
}

#[test]
fn linear_spiral_cam_keeps_sharp_corners_and_matches_analytical_volume() {
    let mut s = Session::default();
    let r0 = 20.0_f64;
    let h = 10.0_f64;
    let t = 6.0_f64;
    let r = run(
        &mut s,
        "solid.cam",
        json!({
            "base_radius": r0,
            "roller_radius": 0.0,
            "thickness": t,
            "fit_tolerance": 0.005,
            "stages": [
                {"law": "linear", "sweep_deg": 180.0, "end_lift": h},
                {"law": "linear", "sweep_deg": 180.0, "end_lift": 0.0}
            ]
        }),
    );
    assert_eq!(r["c0_continuous"], true);
    assert_eq!(r["c1_continuous"], false);
    assert_eq!(r["profile_curves"], 2);
    let want_lever = h / PI;
    assert!((r["max_lever_radius"].as_f64().unwrap() - want_lever).abs() < 1e-9);
    let want_phi = (want_lever / r0).det_atan().to_degrees();
    assert!((r["max_pressure_angle_deg"].as_f64().unwrap() - want_phi).abs() < 1e-6);

    // Exact area of symmetric Archimedean spiral (0..pi rising r0..r0+h, pi..2pi returning):
    // A = int_0^pi (r0 + (h/pi)*theta)^2 dtheta = pi * (r0^2 + r0*h + h^2/3).
    let exact_area = PI * (r0 * r0 + r0 * h + h * h / 3.0);
    let expected_vol = exact_area * t;
    let vol = r["volume_mm3"].as_f64().unwrap();
    assert!((vol - expected_vol).abs() / expected_vol < 2e-3, "measured volume {vol} vs exact {expected_vol}");
}

#[test]
fn sketch_only_mode_creates_profile_without_extruding() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "solid.cam",
        json!({
            "base_radius": 20.0,
            "roller_radius": 3.0,
            "stages": [
                {"law": "cycloidal", "sweep_deg": 180.0, "end_lift": 8.0},
                {"law": "cycloidal", "sweep_deg": 180.0, "end_lift": 0.0}
            ]
        }),
    );
    assert!(r.get("body").is_none());
    assert!(r.get("volume_mm3").is_none());
    assert!(r["sketch"].as_u64().is_some());
    assert!(s.model.state().bodies.is_empty());
}

#[test]
fn hostile_and_undercutting_params_refuse_atomically() {
    let mut s = Session::default();
    let bad_calls = [
        // Missing stages
        json!({"base_radius": 20.0}),
        // Empty stages
        json!({"base_radius": 20.0, "stages": []}),
        // Sweep != 360
        json!({"base_radius": 20.0, "stages": [{"law": "dwell", "sweep_deg": 180.0, "end_lift": 0.0}]}),
        // Open closure
        json!({"base_radius": 20.0, "stages": [{"law": "harmonic", "sweep_deg": 360.0, "end_lift": 5.0}]}),
        // Undercutting roller follower
        json!({
            "base_radius": 10.0,
            "roller_radius": 20.0,
            "thickness": 5.0,
            "stages": [
                {"law": "harmonic", "sweep_deg": 60.0, "end_lift": 15.0},
                {"law": "harmonic", "sweep_deg": 60.0, "end_lift": 0.0},
                {"law": "dwell", "sweep_deg": 240.0, "end_lift": 0.0}
            ]
        }),
        // Bore without thickness
        json!({
            "base_radius": 20.0,
            "bore_diameter": 8.0,
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
        // Bore too large for base circle
        json!({
            "base_radius": 10.0,
            "thickness": 5.0,
            "bore_diameter": 19.5,
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
        // Non-positive base radius
        json!({
            "base_radius": -5.0,
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
    ];
    for p in bad_calls {
        assert!(s.execute("solid.cam", &p).is_err(), "must refuse {p}");
    }
    assert!(s.doc.features.is_empty(), "refused calls must leave the document untouched");
}
