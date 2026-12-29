//! Unit tests for `cargo xtask drawing-standards --remeasure`: paper-number precision parsing, exact kernel
//! re-measurement across all dimension kinds, unit conversion, and drift/error detection.

use std::f64::consts::PI;

use serde_json::{Value, json};

use super::super::{
    format_readable, report,
    scene::{SheetBundle, Standard},
};
use super::measure::{ParsedPaper, RemeasureBundle, check_bundle, mm_to_display_units, parse_paper_measurement};

fn parse_bundle(v: Value) -> RemeasureBundle {
    serde_json::from_value(v).expect("valid synthetic remeasure bundle")
}

/// Exact analytic block 100 x 60 x 20 mm with a Ø12 through hole centred at (30, 25),
/// a 45° sloped chamfer edge, a sphere boss R=8, and a 90° countersink cone (half-angle 45°).
fn synthetic_plate_body() -> Value {
    json!({
        "faces": [
            { "index": 0, "name": "f_left", "area": 1200.0, "plane_normal": [-1.0, 0.0, 0.0], "point": [0.0, 30.0, 10.0] },
            { "index": 1, "name": "f_right", "area": 1200.0, "plane_normal": [1.0, 0.0, 0.0], "point": [100.0, 30.0, 10.0] },
            { "index": 2, "name": "f_hole", "area": 2.0 * PI * 6.0 * 20.0, "cylinder": { "origin": [30.0, 25.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 6.0 } },
            { "index": 3, "name": "f_hole2", "area": 2.0 * PI * 6.0 * 20.0, "cylinder": { "origin": [70.0, 25.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 6.0 } },
            { "index": 4, "name": "f_sphere", "area": 4.0 * PI * 64.0, "sphere": { "center": [50.0, 40.0, 20.0], "radius": 8.0 } },
            { "index": 5, "name": "f_cone", "area": 100.0, "cone": { "apex": [30.0, 25.0, 14.0], "axis": [0.0, 0.0, 1.0], "half_angle_deg": 45.0 } }
        ],
        "edges": [
            { "index": 0, "name": "e_bot", "start": [0.0, 0.0, 0.0], "end": [100.0, 0.0, 0.0], "mid": [50.0, 0.0, 0.0], "length": 100.0 },
            { "index": 1, "name": "e_left", "start": [0.0, 0.0, 0.0], "end": [0.0, 60.0, 0.0], "mid": [0.0, 30.0, 0.0], "length": 60.0 },
            { "index": 2, "name": "e_right", "start": [100.0, 0.0, 0.0], "end": [100.0, 60.0, 0.0], "mid": [100.0, 30.0, 0.0], "length": 60.0 },
            { "index": 3, "name": "e_diag", "start": [0.0, 0.0, 0.0], "end": [40.0, 40.0, 0.0], "mid": [20.0, 20.0, 0.0], "length": 40.0 * std::f64::consts::SQRT_2 },
            { "index": 4, "name": "e_hole_rim", "start": [36.0, 25.0, 20.0], "end": [36.0, 25.0, 20.0], "mid": [24.0, 25.0, 20.0], "length": 2.0 * PI * 6.0 },
            { "index": 5, "name": "e_hole2_rim", "start": [76.0, 25.0, 20.0], "end": [76.0, 25.0, 20.0], "mid": [64.0, 25.0, 20.0], "length": 2.0 * PI * 6.0 }
        ]
    })
}

fn front_basis() -> Value {
    json!({
        "origin": [0.0, 0.0, 0.0],
        "x": [1.0, 0.0, 0.0],
        "y": [0.0, 1.0, 0.0],
        "direction": [0.0, 0.0, -1.0]
    })
}

fn side_basis() -> Value {
    json!({
        "origin": [0.0, 0.0, 0.0],
        "x": [1.0, 0.0, 0.0],
        "y": [0.0, 0.0, 1.0],
        "direction": [0.0, -1.0, 0.0]
    })
}

#[test]
fn parses_paper_measurements_and_precision() {
    assert_eq!(parse_paper_measurement("25.40"), Some(ParsedPaper { value: 25.4, decimals: 2 }));
    assert_eq!(parse_paper_measurement("Ø12,5"), Some(ParsedPaper { value: 12.5, decimals: 1 }));
    assert_eq!(parse_paper_measurement("4X Ø6"), Some(ParsedPaper { value: 6.0, decimals: 0 }));
    assert_eq!(parse_paper_measurement("(1.000)"), Some(ParsedPaper { value: 1.0, decimals: 3 }));
    assert_eq!(parse_paper_measurement("45.0°"), Some(ParsedPaper { value: 45.0, decimals: 1 }));
    assert_eq!(parse_paper_measurement("25.00 ±0.10"), Some(ParsedPaper { value: 25.0, decimals: 2 }));
    assert_eq!(parse_paper_measurement("SØ16.00"), Some(ParsedPaper { value: 16.0, decimals: 2 }));
    assert_eq!(parse_paper_measurement("SEE NOTE"), None);

    let p2 = ParsedPaper { value: 12.34, decimals: 2 };
    assert!((p2.precision_tolerance() - 0.005001).abs() < 1e-9);
    assert!((mm_to_display_units(25.4, "in").expect("in") - 1.0).abs() < 1e-12);
}

#[test]
fn all_dimension_kinds_pass_when_matching_exact_kernel() {
    let bundle = parse_bundle(json!({
        "sheet": "Sheet 1",
        "units": "mm",
        "bodies": { "Plate": synthetic_plate_body() },
        "views": { "v_front": front_basis(), "v_side": side_basis() },
        "dimensions": [
            {
                "dimension": "d_faces",
                "view": "v_front",
                "status": "ok",
                "value": 100.0,
                "text": "100.00",
                "record": { "decimals": 2, "kind": { "faces": { "a": { "body": "Plate", "name": "f_left" }, "b": { "body": "Plate", "name": "f_right" }, "direction": "horizontal" } } }
            },
            {
                "dimension": "d_length",
                "view": "v_front",
                "status": "ok",
                "value": 60.0,
                "text": "60.00",
                "record": { "decimals": 2, "kind": { "length": { "edge": { "body": "Plate", "name": "e_left" }, "direction": "vertical", "reading": "projected" } } }
            },
            {
                "dimension": "d_linear",
                "view": "v_front",
                "status": "ok",
                "value": 30.0,
                "text": "30.00",
                "record": { "decimals": 2, "kind": { "linear": {
                    "a": { "body": "Plate", "edges": ["e_bot", "e_left"], "centre": false },
                    "b": { "body": "Plate", "edges": ["e_hole_rim"], "centre": true },
                    "direction": "horizontal",
                    "reading": "projected"
                } } }
            },
            {
                "dimension": "d_angle",
                "view": "v_front",
                "status": "ok",
                "value": 45.0,
                "text": "45.0°",
                "record": { "decimals": 1, "kind": { "angle": { "a": { "body": "Plate", "name": "e_bot" }, "b": { "body": "Plate", "name": "e_diag" }, "reading": "projected", "other_side": false } } }
            },
            {
                "dimension": "d_angle_hole_axis",
                "view": "v_side",
                "status": "ok",
                "value": 90.0,
                "text": "90.0°",
                "record": { "decimals": 1, "kind": { "angle": { "a": { "axis": { "body": "Plate", "name": "f_hole" } }, "b": { "body": "Plate", "name": "e_bot" }, "reading": "projected" } } }
            },
            {
                "dimension": "d_angle_cone_axis",
                "view": "v_side",
                "status": "ok",
                "value": 90.0,
                "text": "90.0°",
                "record": { "decimals": 1, "kind": { "angle": { "a": { "axis": { "body": "Plate", "name": "f_cone" } }, "b": { "body": "Plate", "name": "e_bot" }, "reading": "projected" } } }
            },
            {
                "dimension": "d_radial",
                "view": "v_front",
                "status": "ok",
                "value": 12.0,
                "text": "Ø12.00",
                "record": { "decimals": 2, "kind": { "radial": { "edge": { "body": "Plate", "name": "e_hole_rim" }, "diameter": true } } }
            },
            {
                "dimension": "d_cyl",
                "view": "v_side",
                "status": "ok",
                "value": 12.0,
                "text": "Ø12.00",
                "record": { "decimals": 2, "kind": { "cylinder": { "face": { "body": "Plate", "name": "f_hole" } } } }
            },
            {
                "dimension": "d_sphere",
                "view": "v_front",
                "status": "ok",
                "value": 16.0,
                "text": "SØ16.00",
                "record": { "decimals": 2, "kind": { "sphere": { "face": { "body": "Plate", "name": "f_sphere" } } } }
            },
            {
                "dimension": "d_cone",
                "view": "v_side",
                "status": "ok",
                "value": 90.0,
                "text": "90.0°",
                "record": { "decimals": 1, "kind": { "cone": { "face": { "body": "Plate", "name": "f_cone" } } } }
            },
            {
                "dimension": "d_sil",
                "view": "v_side",
                "status": "ok",
                "value": 52.0,
                "text": "52.00",
                "record": { "decimals": 2, "kind": { "silhouettes": {
                    "a": { "face": { "body": "Plate", "name": "f_hole" }, "side": "far" },
                    "b": { "face": { "body": "Plate", "name": "f_hole2" }, "side": "far" },
                    "direction": "horizontal"
                } } }
            },
            {
                "dimension": "d_ord",
                "view": "v_front",
                "status": "ok",
                "members": [
                    { "value": 30.0, "text": "30.00" },
                    { "value": 70.0, "text": "70.00" }
                ],
                "record": { "decimals": 2, "kind": { "ordinate": {
                    "origin": { "body": "Plate", "edges": ["e_bot", "e_left"], "centre": false },
                    "targets": [
                        { "body": "Plate", "edges": ["e_hole_rim"], "centre": true },
                        { "body": "Plate", "edges": ["e_hole2_rim"], "centre": true }
                    ],
                    "direction": "horizontal"
                } } }
            },
            {
                "dimension": "d_chain",
                "view": "v_front",
                "status": "ok",
                "members": [
                    { "value": 30.0, "text": "30.00" },
                    { "value": 40.0, "text": "40.00" },
                    { "value": 30.0, "text": "30.00" }
                ],
                "record": { "decimals": 2, "kind": { "chain": {
                    "points": [
                        { "body": "Plate", "edges": ["e_bot", "e_left"], "centre": false },
                        { "body": "Plate", "edges": ["e_hole_rim"], "centre": true },
                        { "body": "Plate", "edges": ["e_hole2_rim"], "centre": true },
                        { "body": "Plate", "edges": ["e_bot", "e_right"], "centre": false }
                    ],
                    "direction": "horizontal"
                } } }
            }
        ],
        "paper_texts": {
            "d_ord": ["0", "30.00", "70.00"]
        }
    }));

    let report = check_bundle(&bundle);
    assert!(report.passed, "all exact dimensions should pass: {:?}", report.results);
    assert_eq!(report.checked_count, 16);
    assert_eq!(report.failure_count, 0);
}

#[test]
fn fails_when_paper_differs_beyond_displayed_precision_and_passes_within_rounding() {
    // Edge length is 25.404 mm -> 1.000157... in; displayed as "1.000" (3 decimals, tol 0.0005 in) passes,
    // while "1.002" differs by ~0.00184 in > 0.0005 in and fails.
    let make_inch = |paper: &str| {
        parse_bundle(json!({
            "sheet": "Sheet 1",
            "units": "in",
            "bodies": {
                "Block": {
                    "faces": [],
                    "edges": [{ "index": 0, "name": "e0", "start": [0.0, 0.0, 0.0], "end": [25.404, 0.0, 0.0], "mid": [12.702, 0.0, 0.0], "length": 25.404 }]
                }
            },
            "views": { "v0": front_basis() },
            "dimensions": [{
                "dimension": "d1",
                "view": "v0",
                "status": "ok",
                "value": 25.404,
                "text": paper,
                "record": { "decimals": 3, "kind": { "length": { "edge": { "body": "Block", "name": "e0" }, "direction": "horizontal", "reading": "projected" } } }
            }],
            "paper_texts": { "d1": [paper] }
        }))
    };

    let good = check_bundle(&make_inch("1.000"));
    assert!(good.passed, "within half-ULP should pass: {:?}", good.results);

    let bad = check_bundle(&make_inch("1.002"));
    assert!(!bad.passed);
    assert_eq!(bad.failure_count, 1);
    let reason = bad.results[0].reason.as_deref().unwrap_or("");
    assert!(reason.contains("exceeds displayed precision"), "got: {reason}");
}

#[test]
fn detects_wrong_internal_value_lost_status_and_undrawn_dimensions() {
    let bundle = parse_bundle(json!({
        "sheet": "Sheet 1",
        "units": "mm",
        "bodies": { "Plate": synthetic_plate_body() },
        "views": { "v_front": front_basis() },
        "dimensions": [
            {
                "dimension": "d_wrong_snap",
                "view": "v_front",
                "status": "ok",
                "value": 14.0,
                "text": "Ø12.00",
                "record": { "decimals": 2, "kind": { "radial": { "edge": { "body": "Plate", "name": "e_hole_rim" }, "diameter": true } } }
            },
            {
                "dimension": "d_lost",
                "view": "v_front",
                "status": "lost",
                "why": "edge removed",
                "record": { "decimals": 2, "kind": { "radial": { "edge": { "body": "Plate", "name": "e_hole_rim" }, "diameter": true } } }
            },
            {
                "dimension": "d_undrawn",
                "view": "v_front",
                "status": "ok",
                "value": 12.0,
                "text": "Ø12.00",
                "record": { "decimals": 2, "kind": { "radial": { "edge": { "body": "Plate", "name": "e_hole_rim" }, "diameter": true } } }
            }
        ],
        "drawn_flags": { "d_undrawn": false }
    }));

    let report = check_bundle(&bundle);
    assert!(!report.passed);
    assert_eq!(report.failure_count, 3);
    let mut combined = self::report(&SheetBundle::default(), Standard::Asme, Vec::new());
    combined.add_remeasure(report);
    let readable = format_readable(&combined);
    assert!(readable.contains("FAIL (3 findings)"));
    assert!(readable.contains("d_wrong_snap"));
    assert!(readable.contains("d_lost"));
    assert!(readable.contains("d_undrawn"));
}
