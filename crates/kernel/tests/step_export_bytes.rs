//! SolidCraft's STEP export and its round trip.
//!
//! Every STEP file in the repository's STEP fixtures (`tests/step-conformance`,
//! `tests/step-regressions` and the import kernel cases) is read and written back through
//! `step_export_bodies`. The writer is deterministic: a second export of the same bodies is the
//! same bytes. The written file is then read again: the same bodies, each with the same face
//! count and its volume within 1e-6 (relative) of the first read. A small assembly with names
//! and a colour goes through `step_export_products` the same way.

use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, cylinder, measure, step_export_bodies, step_export_products, step_import};
use solidcraft_values::Vec3;

/// The fixtures, relative to the repository root, in sorted order.
fn fixtures(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut walk = vec![root.join("tests/step-conformance"), root.join("tests/step-regressions"), root.join("tests/kernel-cases/import")];
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk.push(path);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("step") || x.eq_ignore_ascii_case("stp")) {
                out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// Each body's (face count, volume) as read.
fn measures(bodies: &[solidcraft_kernel::ImportedBody]) -> Vec<(usize, f64)> {
    bodies
        .iter()
        .map(|b| {
            let m = measure(&b.body).unwrap();
            (m.faces, m.volume)
        })
        .collect()
}

/// The export reads back as the same bodies: face counts equal, volumes within 1e-6.
fn round_trip(name: &str, first: &[(usize, f64)], text: &str) -> Result<(), String> {
    let again = step_import(text).map_err(|e| format!("{name}: the export does not read back: {e}"))?;
    let second = measures(&again.bodies);
    if first.len() != second.len() {
        return Err(format!("{name}: {} bodies read back as {}", first.len(), second.len()));
    }
    for (i, ((f0, v0), (f1, v1))) in first.iter().zip(&second).enumerate() {
        if f0 != f1 {
            return Err(format!("{name}: body {i}: {f0} faces read back as {f1}"));
        }
        if (v0 - v1).abs() > 1e-6 * v0.abs().max(v1.abs()) {
            return Err(format!("{name}: body {i}: volume {v0} read back as {v1}"));
        }
    }
    Ok(())
}

/// Fixtures scx's import refuses (see the ignored tests that name them in `step_in`): an edge
/// written with no curve, an edge whose raised accuracy outgrows its length and a loop through a
/// pole scx cannot decide (scx bugs).
const SCX_REFUSES: &[&str] = &["block_bore_rim_edge_without_curve.step", "block_edge_off_its_face.step", "tiny_rounds_coarse_tolerance.step"];

#[test]
fn step_export_is_deterministic_and_reads_back() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut failures = Vec::new();
    for name in fixtures(&root) {
        let text = std::fs::read_to_string(root.join(&name)).unwrap();
        let imp = match step_import(&text) {
            Ok(imp) => imp,
            // A fixture whose solids need a kind of STEP data scx does not build yet (its
            // `step_waits_*` gaps, [`SCX_REFUSES`]) has nothing to write back; any other failure
            // is one.
            Err(e) if e.to_string().contains("not built yet") || SCX_REFUSES.iter().any(|f| name.ends_with(f)) => {
                eprintln!("{name}: skipped, scx gap: {e}");
                continue;
            }
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let bodies: Vec<ExportBody> = imp.bodies.iter().map(|b| ExportBody { name: b.name.clone(), body: &b.body, color: b.color }).collect();
        let file_name = name.rsplit('/').next().unwrap_or(&name).to_string();
        let header = StepHeader { file_name, ..Default::default() };
        let out = step_export_bodies(&bodies, &header).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = step_export_bodies(&bodies, &header).unwrap_or_else(|e| panic!("{name}: {e}"));
        if out != again {
            failures.push(format!("{name}: two exports differ"));
        }
        if let Err(e) = round_trip(&name, &measures(&imp.bodies), &out) {
            failures.push(e);
        }
    }
    // An assembly: a part placed twice, names (one not ASCII) and a colour.
    let bx = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
    let pin = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
    let rot90 = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, 0.0, 0.0, 1.0]];
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 5.0, 1.0]];
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Root Ä".into(),
            bodies: vec![ExportBody { name: "Base".into(), body: &bx, color: Some([1.0, 0.0, 0.0]) }],
            children: vec![(1, shift, "Pin:1".into()), (1, rot90, String::new())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Shaft".into(), body: &pin, color: None }],
            children: vec![],
        },
    ];
    let header = StepHeader {
        part_number: String::new(),
        revision: String::new(),
        file_name: "assembly.step".into(),
        time_stamp: "2026-11-12T00:00:00".into(),
        author: "a".into(),
        organization: "o".into(),
        description: "d".into(),
        ..Default::default()
    };
    let out = step_export_products(&products, 0, &header).unwrap();
    assert_eq!(out, step_export_products(&products, 0, &header).unwrap(), "the assembly's two exports differ");
    let imp = step_import(&out).unwrap();
    assert_eq!(imp.bodies.len(), 3, "the base and the pin twice");
    assert!(imp.bodies.iter().any(|b| b.color == Some([1.0, 0.0, 0.0])), "the base keeps its colour");
    assert!(failures.is_empty(), "round trips: {failures:#?}");
}

/// Kernel case 3098 is a 30 × 20 × 10 block whose 12 straight edges are degree-1 B-splines on the
/// knots (0, 1e-7). Its export reads back as the same block, measured against its closed form
/// (V = 6000, A = 2(600 + 300 + 200) = 2200, box [0, 30] × [0, 20] × [0, 10], 6 faces, 12 edges,
/// 8 vertices) to measure's integration accuracy (1e-8 relative).
#[test]
fn the_tiny_knot_span_block_exports_and_reads_back_as_the_block() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/kernel-cases/import/3098-bspline-edges-over-tiny-knot-span/input.step")).unwrap();
    let imp = step_import(&text).unwrap();
    let bodies: Vec<ExportBody> = imp.bodies.iter().map(|b| ExportBody { name: b.name.clone(), body: &b.body, color: b.color }).collect();
    let out = step_export_bodies(&bodies, &StepHeader { file_name: "input.step".into(), ..Default::default() }).unwrap();

    let again = step_import(&out).unwrap();
    assert_eq!(again.bodies.len(), 1);
    let b = &again.bodies[0];
    assert!(b.closed);
    let m = measure(&b.body).unwrap();
    let rel = |a: f64, b: f64| (a - b).abs() / b.abs();
    assert!(rel(m.volume, 6000.0) <= 1e-8, "volume {}", m.volume);
    assert!(rel(m.area, 2200.0) <= 1e-8, "area {}", m.area);
    assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8));
    let (lo, hi) = (m.bbox.min, m.bbox.max);
    for (got, want) in [(lo.x, 0.0), (lo.y, 0.0), (lo.z, 0.0), (hi.x, 30.0), (hi.y, 20.0), (hi.z, 10.0)] {
        assert!((got - want).abs() <= 1e-8 * 30.0, "box {lo:?} .. {hi:?}");
    }
}
