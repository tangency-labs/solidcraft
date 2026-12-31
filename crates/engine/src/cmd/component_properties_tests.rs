use crate::Session;
use cad_geom::det::DetMath;
use cad_values::{Vec2, Vec3};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap()
}
fn close(actual: &Value, expected: f64) {
    assert!((actual.as_f64().unwrap() - expected).abs() < 1e-6, "{actual} != {expected}");
}
fn box_in(s: &mut Session, name: &str) -> (u64, u64, String) {
    box_at(s, name, 0.0)
}
/// A new component in the active one, holding a 10 mm cube with its corner at `x` on the X axis.
fn box_at(s: &mut Session, name: &str, x: f64) -> (u64, u64, String) {
    let c = run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    let body = s.model.state().bodies.last().unwrap().name.clone();
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap(), body)
}

#[test]
fn assembly_counts_instances_and_resolves_original_materials() {
    let mut s = Session::default();
    let (component, occurrence, body) = box_in(&mut s, "Block");
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
    let rho = s.doc.density(&body);
    let root = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(root["body_count"], 2);
    close(&root["total"]["mass_g"], 2.0 * rho);
    close(&root["total"]["volume_mm3"], 2000.0);
    close(&root["total"]["center_of_mass"][0], 15.0);
    let first = run(&mut s, "component.properties", json!({"component": component}));
    assert_eq!(first["body_count"], 1);
    close(&first["total"]["center_of_mass"][0], 5.0);
    let second = run(&mut s, "occurrence.properties", json!({"occurrence": copy["occurrence"]}));
    close(&second["total"]["center_of_mass"][0], 25.0);
    assert_eq!(second["bodies"][0]["material"], "Steel");
    assert_eq!(first["path"], json!([occurrence]));
}

#[test]
fn mass_centroid_is_density_weighted_and_pending_moves_are_read_only() {
    let mut s = Session::default();
    let (a, oa, steel) = box_in(&mut s, "Steel block");
    run(&mut s, "material.assign", json!({"bodies": [steel], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (_, ob, plastic) = box_in(&mut s, "Plastic block");
    run(&mut s, "material.assign", json!({"bodies": [plastic], "material": "ABS Plastic"}));
    run(&mut s, "occurrence.move", json!({"occurrence": ob, "translate": [30, 0, 0], "capture": false}));
    let doc = s.doc.clone();
    let moves = s.pending_moves.clone();
    let r = run(&mut s, "component.properties", json!({"component": 0}));
    let ra = s.doc.density(&steel);
    let rb = s.doc.density(&plastic);
    close(&r["total"]["center_of_mass"][0], (5.0 * ra + 35.0 * rb) / (ra + rb));
    close(&r["total"]["bbox"]["max"][0], 40.0);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.pending_moves, moves);
    run(&mut s, "occurrence.move", json!({"occurrence": oa, "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
    let r = run(&mut s, "component.properties", json!({"component": a}));
    close(&r["total"]["center_of_mass"][0], 5.0);
    close(&r["total"]["center_of_mass"][1], 5.0);
}

#[test]
fn nested_instances_require_a_path_and_can_exclude_descendants() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let (_, child_occurrence, _) = box_in(&mut s, "Child");
    let copy = run(&mut s, "occurrence.copy", json!({"component": parent["component"], "translate": [100, 0, 0]}));
    assert!(s.execute("occurrence.properties", &json!({"occurrence": child_occurrence})).is_err());
    let r = run(&mut s, "occurrence.properties", json!({"occurrence": child_occurrence, "path": [copy["occurrence"], child_occurrence]}));
    close(&r["total"]["center_of_mass"][0], 105.0);
    let r = run(&mut s, "component.properties", json!({"component": parent["component"]}));
    assert_eq!(r["body_count"], 1);
    let r = run(&mut s, "component.properties", json!({"component": parent["component"], "descendants": false}));
    assert_eq!(r["body_count"], 0);
    assert!(r["total"]["center_of_mass"].is_null());
    assert!(r["total"]["bbox"].is_null());
}

/// Study 8.5: a placement that counts as a reference (a fixture shown for context) adds nothing to
/// what is measured, nor does anything inside it, as in the bill of materials; the placement asked
/// for counts whatever its type. 10 mm cubes along X: a steel block (7.85 g at 0 mm) and a fixture
/// (1.29 g, the default density, at 20 mm) holding a pin (1.29 g at 40 mm).
#[test]
fn a_reference_placement_below_the_one_measured_adds_nothing() {
    let mut s = Session::default();
    let (_, _, block) = box_at(&mut s, "Block", 0.0);
    run(&mut s, "material.assign", json!({"bodies": [block], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (fixture, fixture_occurrence, _) = box_at(&mut s, "Fixture", 20.0);
    let (pin, pin_occurrence, _) = box_at(&mut s, "Pin", 40.0);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let root = |s: &mut Session| run(s, "component.properties", json!({"component": "root"}));
    let counted = |r: &Value| (r["body_count"].as_u64().unwrap(), r["placement_count"].as_u64().unwrap());
    let fixture_type = |s: &mut Session, bom_type: &str| run(s, "component.metadata.set", json!({"component": fixture, "bom_type": bom_type}));
    let occurrence_type = |s: &mut Session, occurrence: u64, bom_type: Value| {
        run(s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": bom_type}));
    };

    let all = root(&mut s);
    assert_eq!(counted(&all), (3, 4), "{all}");
    close(&all["total"]["mass_g"], 7.85 + 1.29 + 1.29);
    close(&all["total"]["center_of_mass"][0], (5.0 * 7.85 + 25.0 * 1.29 + 45.0 * 1.29) / 10.43);

    // The fixture kept for reference: only the block counts.
    fixture_type(&mut s, "reference");
    let block_only = root(&mut s);
    assert_eq!(counted(&block_only), (1, 2), "{block_only}");
    assert_eq!(block_only["bodies"][0]["name"], block.as_str());
    close(&block_only["total"]["mass_g"], 7.85);
    close(&block_only["total"]["volume_mm3"], 1000.0);
    close(&block_only["total"]["area_mm2"], 600.0);
    close(&block_only["total"]["center_of_mass"][0], 5.0);
    close(&block_only["total"]["bbox"]["max"][0], 10.0);
    // Asked for, the fixture counts with the pin it holds, and the pin counts too.
    let by_component = run(&mut s, "component.properties", json!({"component": fixture}));
    let by_occurrence = run(&mut s, "occurrence.properties", json!({"occurrence": fixture_occurrence}));
    for r in [by_component, by_occurrence] {
        assert_eq!(counted(&r), (2, 2), "{r}");
        close(&r["total"]["mass_g"], 2.58);
        close(&r["total"]["center_of_mass"][0], 35.0);
    }
    let pin_by_component = run(&mut s, "component.properties", json!({"component": pin}));
    let pin_by_occurrence = run(&mut s, "occurrence.properties", json!({"occurrence": pin_occurrence}));
    for r in [pin_by_component, pin_by_occurrence] {
        assert_eq!(counted(&r), (1, 1), "{r}");
        close(&r["total"]["mass_g"], 1.29);
    }

    // The occurrence's own type counts, not its component's.
    occurrence_type(&mut s, fixture_occurrence, json!("normal"));
    assert_eq!(root(&mut s), all);
    fixture_type(&mut s, "normal");
    occurrence_type(&mut s, fixture_occurrence, json!("reference"));
    assert_eq!(root(&mut s), block_only);

    // A pin kept for reference inside the fixture: the fixture's own total is its own body.
    occurrence_type(&mut s, fixture_occurrence, Value::Null);
    occurrence_type(&mut s, pin_occurrence, json!("reference"));
    let r = run(&mut s, "component.properties", json!({"component": fixture}));
    assert_eq!(counted(&r), (1, 1), "{r}");
    close(&r["total"]["mass_g"], 1.29);
    let r = root(&mut s);
    assert_eq!(counted(&r), (2, 3), "{r}");
    close(&r["total"]["mass_g"], 7.85 + 1.29);
    // The same pin placed again outside the fixture counts there.
    run(&mut s, "occurrence.copy", json!({"component": pin, "parent": 0, "translate": [20, 0, 0]}));
    let r = root(&mut s);
    assert_eq!(counted(&r), (3, 4), "{r}");
    close(&r["total"]["mass_g"], 7.85 + 1.29 + 1.29);
    close(&r["total"]["bbox"]["max"][0], 70.0);
}

#[test]
fn body_reassignment_offsets_preserve_world_properties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let body = s.model.state().bodies.first().unwrap().name.clone();
    let c = run(&mut s, "component.create", json!({"name": "Moved", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": [body], "component": c["component"]}));
    let r = run(&mut s, "component.properties", json!({"component": c["component"]}));
    close(&r["total"]["center_of_mass"][0], 5.0);
}

fn panel_blank(s: &mut Session, width: f64, height: f64) {
    run(s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, height]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
}

fn perforated_panel(s: &mut Session) {
    panel_blank(s, 20.0, 10.0);
    run(s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"}));
    run(s, "material.assign", json!({"bodies": ["Panel"], "material": "Steel"}));
}

/// Two radius-1 holes centred at (2, 2) and (12, 2), through a 20 x 10 x 0.8 blank.
fn perforated_panel_expected() -> (f64, f64, [f64; 3]) {
    let removed = 2.0 * std::f64::consts::PI * 0.8;
    let volume = 160.0 - removed;
    let area = 448.0 - 0.8 * std::f64::consts::PI;
    (volume, area, [(160.0 * 10.0 - removed * 7.0) / volume, (160.0 * 5.0 - removed * 2.0) / volume, 0.4])
}

/// Center of Mass takes a perforated sheet's holes off too, as Measure and Properties do.
#[test]
fn center_of_mass_of_a_perforated_sheet_includes_its_holes() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let (volume, _, center) = perforated_panel_expected();
    let r = run(&mut s, "inspect.center_of_mass", json!({}));
    close(&r["volume"], volume);
    close(&r["bodies"][0]["volume"], volume);
    for (axis, want) in center.into_iter().enumerate() {
        close(&r["center"][axis], want);
    }
}

#[test]
fn perforated_sheet_properties_include_holes_and_their_off_centre_volume_moment() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let (volume, area, center) = perforated_panel_expected();
    let density = s.doc.density("Panel");
    let doc = s.doc.clone();
    let undo = s.undo.len();
    for command in ["component.properties", "inspect.measure"] {
        let result = run(&mut s, command, json!({}));
        close(&result["total"]["volume_mm3"], volume);
        close(&result["total"]["mass_g"], volume * density / 1000.0);
        close(&result["total"]["area_mm2"], area);
        for (axis, expected) in center.iter().enumerate() {
            close(&result["bodies"][0]["center_of_mass"][axis], *expected);
        }
    }
    let inspected = run(&mut s, "document.inspect", json!({"measure": true}));
    close(&inspected["bodies"][0]["volume_mm3"], volume);
    close(&inspected["bodies"][0]["area_mm2"], area);
    for key in ["faces", "edges", "vertices"] {
        assert_eq!(inspected["bodies"][0][key], inspected["bodies"][0]["kernel"][key], "document.inspect retains kernel {key}");
    }
    assert!(inspected["bodies"][0].get("sheet_metal").is_none());
    let picked = run(&mut s, "inspect.measure", json!({"items": [{"type": "body", "name": "Panel"}]}));
    close(&picked["items"][0]["volume_mm3"], volume);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.undo.len(), undo, "measuring must not add an undo step");
}

#[test]
fn perforated_sheet_instances_keep_physical_properties_in_nested_world_placements() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name": "Subassembly", "grounded": false}));
    let child = run(&mut s, "component.create", json!({"name": "Sheet", "grounded": false}));
    perforated_panel(&mut s);
    let sheet_density = s.doc.density("Panel");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": parent["component"], "translate": [40, 0, 0]}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": parent["occurrence"], "translate": [20, 0, 10], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}),
    );
    box_in(&mut s, "Ballast");
    let ballast_body = s.model.state().bodies.last().unwrap().name.clone();
    run(&mut s, "material.assign", json!({"bodies": [ballast_body], "material": "Aluminum"}));
    let ballast_mass = s.doc.density(&ballast_body);
    let (volume, area, center) = perforated_panel_expected();
    let sheet_mass = volume * sheet_density / 1000.0;
    let first = [20.0 - center[1], center[0], 10.0 + center[2]];
    let second = [40.0 + center[0], center[1], center[2]];
    let doc = s.doc.clone();
    let moves = s.pending_moves.clone();
    let undo = s.undo.len();
    for (parent_occurrence, expected) in [(&parent["occurrence"], first), (&copy["occurrence"], second)] {
        let properties =
            run(&mut s, "occurrence.properties", json!({"occurrence": child["occurrence"], "path": [parent_occurrence, child["occurrence"]]}));
        close(&properties["total"]["volume_mm3"], volume);
        close(&properties["total"]["mass_g"], sheet_mass);
        close(&properties["total"]["area_mm2"], area);
        for (axis, coordinate) in expected.iter().enumerate() {
            close(&properties["total"]["center_of_mass"][axis], *coordinate);
        }
    }
    let properties = run(&mut s, "component.properties", json!({"component": "root"}));
    let mass = 2.0 * sheet_mass + ballast_mass;
    close(&properties["total"]["volume_mm3"], 2.0 * volume + 1000.0);
    close(&properties["total"]["mass_g"], mass);
    for axis in 0..3 {
        close(&properties["total"]["center_of_mass"][axis], (sheet_mass * (first[axis] + second[axis]) + ballast_mass * 5.0) / mass);
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    close(&measured["total"]["volume_mm3"], 2.0 * volume + 1000.0);
    close(&measured["total"]["mass_g"], mass);
    assert_eq!(measured["bodies"].as_array().unwrap().iter().filter(|b| b["sheet_metal"] == true).count(), 2);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.pending_moves, moves);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn perforated_sheet_centroid_follows_a_folded_panel_and_unfolds() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut s = Session::default();
    panel_blank(&mut s, 30.0, 10.0);
    run(
        &mut s,
        "sheet.fold",
        json!({"points": [[10, 0, 0], [10, 10, 0]], "angle": "90 deg", "radius": "0.8", "position": "centerline", "fixed": [2, 5, 0]}),
    );
    let before = run(&mut s, "component.properties", json!({"component": "root"}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "0", "pattern": "square"}));
    let sheet = s.model.state().surface_sheets[0].shown();
    let holes = sheet.perforation_holes(&sheet.perforations[0]);
    assert_eq!(holes.len(), 2);
    // Fold boundaries carry kernel roundoff; keep the analytic centres and the
    // same sub-micrometre tolerance used by the property checks below.
    for (hole, expected) in holes.iter().zip([Vec2::new(1.0, 1.0), Vec2::new(21.0, 1.0)]) {
        assert!(hole.dist(expected) < 1e-6, "{hole:?} != {expected:?}");
    }
    // The right panel turns up by 90 degrees about a y-parallel bend axis at
    // z = radius + thickness. Its mid-plane is radius + thickness/2 from that axis.
    let allowance = FRAC_PI_2 * (0.8 + 0.44 * 0.8);
    let bend_start = 10.0 - allowance / 2.0;
    let right_hole = [bend_start + 1.2, 1.0, 1.6 + 21.0 - bend_start - allowance];
    let old_volume = before["total"]["volume_mm3"].as_f64().unwrap();
    let hole_volume = PI * 0.8;
    let volume = old_volume - 2.0 * hole_volume;
    let result = run(&mut s, "component.properties", json!({"component": "root"}));
    close(&result["total"]["volume_mm3"], volume);
    for (axis, left) in [1.0, 1.0, 0.4].iter().enumerate() {
        let old = before["total"]["center_of_mass"][axis].as_f64().unwrap();
        close(&result["total"]["center_of_mass"][axis], old + hole_volume * (2.0 * old - left - right_hole[axis]) / volume);
    }
    run(&mut s, "sheet.unfold", json!({}));
    let result = run(&mut s, "component.properties", json!({"component": "root"}));
    let volume = 240.0 - 2.0 * hole_volume;
    close(&result["total"]["volume_mm3"], volume);
    for (axis, expected) in [(240.0 * 15.0 - 2.0 * hole_volume * 11.0) / volume, (240.0 * 5.0 - 2.0 * hole_volume) / volume, 0.4].iter().enumerate() {
        close(&result["total"]["center_of_mass"][axis], *expected);
    }
}

#[test]
fn perforated_sheet_correction_rejects_invalid_metadata_without_partial_changes() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let state = s.model.state();
    let measured = solidcraft_kernel::measure(&state.bodies[0].body).unwrap();
    for pitch in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut sheet = state.surface_sheets[0].clone();
        sheet.perforations[0].pitch = pitch;
        let mut actual = measured.clone();
        assert!(sheet.correct_perforation_properties(&mut actual, &solidcraft_doc::IDENTITY).is_err());
        assert_eq!(actual.volume, measured.volume);
        assert_eq!(actual.area, measured.area);
        assert_eq!(actual.centroid, measured.centroid);
    }
    let mut scaled = solidcraft_doc::IDENTITY;
    scaled[0][0] = 2.0;
    let mut sheared = solidcraft_doc::IDENTITY;
    sheared[0][1] = 0.5;
    for placement in [scaled, sheared] {
        let mut actual = measured.clone();
        assert!(state.surface_sheets[0].correct_perforation_properties(&mut actual, &placement).is_err());
        assert_eq!((actual.volume, actual.area, actual.centroid), (measured.volume, measured.area, measured.centroid));
    }
}

#[test]
fn perforated_sheet_body_transfer_preserves_world_mass_and_centroid() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let moved = run(&mut s, "component.create", json!({"name": "MovedSheet", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": moved["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Panel"], "component": moved["component"]}));
    let (volume, _, center) = perforated_panel_expected();
    let mass = volume * s.doc.density("Panel") / 1000.0;
    for command in ["component.properties", "inspect.measure"] {
        let result = run(&mut s, command, json!({"component": "root"}));
        close(&result["total"]["volume_mm3"], volume);
        close(&result["total"]["mass_g"], mass);
        for (axis, expected) in center.iter().enumerate() {
            close(&result["bodies"][0]["center_of_mass"][axis], *expected);
        }
    }
}

#[test]
fn perforated_sheet_inertia_removes_analytic_hole_cylinders_and_turns_with_the_sheet() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Sheet", "grounded": false}));
    perforated_panel(&mut s);
    let (volume, _, center) = perforated_panel_expected();
    let old_center = [10.0, 5.0, 0.4];
    let mut expected = [[0.0; 3]; 3];
    let dimensions: [f64; 3] = [20.0, 10.0, 0.8];
    for i in 0..3 {
        expected[i][i] = 160.0 * (dimensions[(i + 1) % 3].det_powi(2) + dimensions[(i + 2) % 3].det_powi(2)) / 12.0;
    }
    let hole_volume = std::f64::consts::PI * 0.8;
    let own = [hole_volume * (3.0 + 0.64) / 12.0, hole_volume * (3.0 + 0.64) / 12.0, hole_volume / 2.0];
    for hole in [[2.0, 2.0, 0.4], [12.0, 2.0, 0.4]] {
        let d = [0, 1, 2].map(|i| hole[i] - old_center[i]);
        let d2: f64 = d.iter().map(|v| v * v).sum();
        for i in 0..3 {
            for j in 0..3 {
                expected[i][j] -= if i == j { own[i] + hole_volume * d2 } else { 0.0 } - hole_volume * d[i] * d[j];
            }
        }
    }
    let d = [0, 1, 2].map(|i| center[i] - old_center[i]);
    let d2: f64 = d.iter().map(|v| v * v).sum();
    for i in 0..3 {
        for j in 0..3 {
            expected[i][j] = (expected[i][j] - volume * (if i == j { d2 } else { 0.0 } - d[i] * d[j])) * s.doc.density("Panel") / 1000.0;
        }
    }
    let first = run(&mut s, "component.properties", json!({}));
    tensor_close(&first["total"]["inertia_g_mm2"], expected, 1e-9);
    let verify_assembly = |s: &mut Session, tensor: [[f64; 3]; 3], center: [f64; 3]| {
        let assembly = run(s, "assembly.mass_properties", json!({}));
        let occurrence = assembly["occurrences"].as_array().unwrap().iter().find(|o| o["occurrence"] == c["occurrence"]).unwrap();
        let mass = &occurrence["mass"];
        assert!((mass["mass_kg"].as_f64().unwrap() - volume * s.doc.density("Panel") * 1e-6).abs() < 1e-12);
        for (axis, coordinate) in center.iter().enumerate() {
            close(&mass["center_of_mass_mm"][axis], *coordinate);
        }
        tensor_close(&mass["inertia_world_kg_mm2"], tensor.map(|row| row.map(|value| value / 1000.0)), 1e-9);
    };
    verify_assembly(&mut s, expected, center);
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": c["occurrence"], "translate": [100, 40, 10], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}),
    );
    let turned = run(&mut s, "component.properties", json!({}));
    let rotation = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let rotated = solidcraft_geom::inertia::transformed(&expected, &rotation);
    tensor_close(&turned["total"]["inertia_g_mm2"], rotated, 1e-9);
    verify_assembly(&mut s, rotated, [100.0 - center[1], 40.0 + center[0], 10.0 + center[2]]);
}

#[test]
fn properties_reject_hostile_identifiers_and_options() {
    let mut s = Session::default();
    let (_, occurrence, _) = box_in(&mut s, "Block");
    for p in [json!({"component": []}), json!({"component": "missing"}), json!({"descendants": 1})] {
        assert!(s.execute("component.properties", &p).is_err());
    }
    for path in [json!([]), json!(["bad"]), json!([0]), json!(vec![occurrence; 65])] {
        assert!(s.execute("occurrence.properties", &json!({"occurrence": occurrence, "path": path})).is_err());
    }
    for about in [json!("origin"), json!([1, 2]), json!([1, 2, "z"]), json!([f64::MAX, 0, 0]), json!({"x": 1})] {
        assert!(s.execute("component.properties", &json!({"about": about})).is_err(), "{about}");
    }
}

fn tensor(v: &Value) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| v[r][c].as_f64().unwrap_or_else(|| panic!("no [{r}][{c}] in {v}"))))
}

#[cfg(feature = "solidcore")]
/// A perforation hole that a fold made after its field runs through is bent with the sheet, as a
/// press brake bends perforated stock: what it takes off is the bend's own map of it. The sheet
/// weighs as with the same hole cut into its flat and folded with it, which the kernel measures
/// exactly: a hole wholly in the bend's zone, and one across its tangent line. Physical
/// Properties takes a body's inertia from its tessellation, so its number agrees to 2e-4; the
/// hole's inertia is checked on SMLib's exact moments of both bodies.
#[test]
fn perforated_sheet_hole_a_later_fold_runs_through_weighs_as_the_same_hole_cut_and_folded() {
    // A 60 x 40 x 0.8 plate folded 90° at R 8 about x = 30 (its zone about 13 wide), and a hole
    // of radius 2: one field of a single hole, its outline a square round it.
    let (r, m, x0, yc) = (2.0, 0.5, 30.0, 20.0);
    let fold = json!({"points": [[x0, 0, 0], [x0, 40, 0]], "angle": "90 deg", "radius": "8", "position": "centerline", "fixed": [5, 20, 0]});
    for (what, xc) in [("in the zone", x0), ("across the tangent line", x0 + 6.0)] {
        let mut perforated = Session::default();
        panel_blank(&mut perforated, 60.0, 40.0);
        run(&mut perforated, "sketch.create", json!({"plane": "XY", "name": "Spot"}));
        run(&mut perforated, "sketch.rectangle.two_point", json!({"p0": [xc - r - m, yc - r - m], "p1": [xc + r + m, yc + r + m]}));
        run(&mut perforated, "sketch.finish", json!({}));
        run(&mut perforated, "sheet.perforate", json!({"diameter": 2.0 * r, "pitch": 30, "margin": m, "pattern": "square", "sketch": "Spot"}));
        run(&mut perforated, "sheet.fold", fold.clone());
        assert_eq!(run(&mut perforated, "sheet.flat_pattern", json!({}))["perforations"][0]["count"], 1, "{what}");
        let mut cut = Session::default();
        panel_blank(&mut cut, 60.0, 40.0);
        run(&mut cut, "sheet.fold", fold.clone());
        run(&mut cut, "sheet.unfold", json!({}));
        run(&mut cut, "solid.cylinder", json!({"radius": r, "height": 20, "base": [xc, yc, -10], "axis": "Z", "operation": "cut"}));
        run(&mut cut, "sheet.refold", json!({}));
        let (a, b) = (run(&mut perforated, "component.properties", json!({})), run(&mut cut, "component.properties", json!({})));
        for key in ["volume_mm3", "area_mm2"] {
            let (x, y) = (a["total"][key].as_f64().unwrap(), b["total"][key].as_f64().unwrap());
            assert!((x - y).abs() < 1e-9 * y, "{what}: {key} {x} vs {y}");
        }
        for k in 0..3 {
            let (x, y) = (a["total"]["center_of_mass"][k].as_f64().unwrap(), b["total"]["center_of_mass"][k].as_f64().unwrap());
            assert!((x - y).abs() < 1e-8, "{what}: centre of mass {k}: {x} vs {y}");
        }
        tensor_close(&a["total"]["inertia_g_mm2"], tensor(&b["total"]["inertia_g_mm2"]), 2e-4);
        // Exactly: the folded plate's moments less the bent hole are those of the plate with the
        // hole cut and folded, to 1e-4 of the hole's own inertia about its own centre of mass
        // (SMLib integrates each body to 1e-8 of its own).
        let (plate, want) = (exact_mass(&perforated), exact_mass(&cut));
        let mut got = plate;
        perforated.model.state().surface_sheets[0].correct_perforation_mass_properties(&mut got, &solidcraft_doc::IDENTITY).unwrap();
        // The hole: what the plate loses, taken about the hole's own centre.
        let shifted = solidcraft_geom::inertia::shifted;
        let v = plate.volume - got.volume;
        let at = (plate.centroid * plate.volume - got.centroid * got.volume) / v;
        let mut lost = shifted(&plate.inertia, plate.volume, got.centroid - plate.centroid);
        for (row, g) in lost.iter_mut().zip(got.inertia) {
            for (x, y) in row.iter_mut().zip(g) {
                *x -= y;
            }
        }
        let own = shifted(&lost, -v, got.centroid - at);
        let hole = own.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
        assert!(hole > 10.0 && hole < 30.0, "{what}: the hole's own inertia {own:?}");
        for (g, w) in got.inertia.iter().flatten().zip(want.inertia.iter().flatten()) {
            assert!((g - w).abs() <= 1e-4 * hole, "{what}: inertia {:?} vs {:?} (the hole's own {hole})", got.inertia, want.inertia);
        }
    }
}

#[cfg(feature = "solidcore")]
/// The session's first body's volume, centre and inertia at unit density, integrated by SMLib on
/// its exact faces (at `solidcraft_smlib::MEASURE_ACCURACY`, 1e-8).
fn exact_mass(s: &Session) -> solidcraft_geom::MassProperties {
    let state = s.model.state();
    let m = state.bodies[0].body.smlib().unwrap().mass_properties(1e-8).unwrap();
    let [x, y, z] = m.centroid;
    solidcraft_geom::MassProperties { volume: m.volume, centroid: Vec3::new(x, y, z), inertia: m.inertia_tensor() }
}

/// A U plate folded across one arm, with a field on the other arm at the fold's height: its holes
/// lie level with the bend's zone, beside its end, on the panel that stays flat. Each is a cylinder
/// through that panel, so the sheet weighs as the plate less six of them.
#[test]
fn perforated_sheet_holes_beside_a_bends_end_level_with_its_zone_are_cylinders_on_their_panel() {
    // The U: a base 60 x 15, arms 20 wide up to y = 40, the gap between them x 20…40. The left arm
    // folds 90° at R 2 about y = 30, the line drawn across it alone, so the right arm stays.
    let u = |s: &mut Session| {
        run(s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [40, 40], [40, 15], [20, 15], [20, 40], [0, 40]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
    };
    let fold = json!({"points": [[0, 30, 0], [20, 30, 0]], "angle": "90 deg", "radius": "2", "position": "centerline", "fixed": [30, 5, 0]});
    let mut plain = Session::default();
    u(&mut plain);
    run(&mut plain, "sheet.fold", fold.clone());
    let mut perforated = Session::default();
    u(&mut perforated);
    // Holes of radius 1 on a square grid of pitch 5, margin 0.5, inside x 41.5…58.5, y 28.5…36.5:
    // from (41.5 + 1.5, 28.5 + 1.5), x 43, 48, 53 and y 30, 35. The row at y = 30 lies on the
    // fold's line, its holes across the zone's whole width (about 3.7) but 23 past its end.
    run(&mut perforated, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut perforated, "sketch.rectangle.two_point", json!({"p0": [41.5, 28.5], "p1": [58.5, 36.5]}));
    run(&mut perforated, "sketch.finish", json!({}));
    run(&mut perforated, "sheet.perforate", json!({"diameter": 2, "pitch": 5, "margin": 0.5, "pattern": "square", "sketch": "Field"}));
    run(&mut perforated, "sheet.fold", fold);
    let sheet = perforated.model.state().surface_sheets[0].shown();
    let mut holes: Vec<(f64, f64)> = sheet.perforation_holes(&sheet.perforations[0]).iter().map(|h| (h.x, h.y)).collect();
    holes.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
    let want = [(43.0, 30.0), (48.0, 30.0), (53.0, 30.0), (43.0, 35.0), (48.0, 35.0), (53.0, 35.0)];
    assert_eq!(holes.len(), want.len(), "{holes:?}");
    for (h, w) in holes.iter().zip(want) {
        assert!((h.0 - w.0).abs() < 1e-9 && (h.1 - w.1).abs() < 1e-9, "{holes:?}");
    }
    // Six cylinders of radius 1 through the 0.8 base, round (x, y, 0.4): each takes 0.8π of
    // volume and adds 2π·0.8 of wall for 2π of faces. Σx = 2(43 + 48 + 53) = 288,
    // Σy = 3(30 + 35) = 195, Σz = 6·0.4 = 2.4.
    let (a, b) = (run(&mut perforated, "component.properties", json!({})), run(&mut plain, "component.properties", json!({})));
    let pi = std::f64::consts::PI;
    let (v0, a0) = (b["total"]["volume_mm3"].as_f64().unwrap(), b["total"]["area_mm2"].as_f64().unwrap());
    let v = v0 - 6.0 * 0.8 * pi;
    let area = a0 + 6.0 * (2.0 * pi * 0.8 - 2.0 * pi);
    let got = (a["total"]["volume_mm3"].as_f64().unwrap(), a["total"]["area_mm2"].as_f64().unwrap());
    assert!((got.0 - v).abs() < 1e-9 * v, "volume {} vs {v}", got.0);
    assert!((got.1 - area).abs() < 1e-9 * area, "area {} vs {area}", got.1);
    for (k, sum) in [288.0, 195.0, 2.4].into_iter().enumerate() {
        let c0 = b["total"]["center_of_mass"][k].as_f64().unwrap();
        let want = (v0 * c0 - 0.8 * pi * sum) / v;
        let got = a["total"]["center_of_mass"][k].as_f64().unwrap();
        assert!((got - want).abs() < 1e-8, "centre of mass {k}: {got} vs {want}");
    }
}

/// The same on an L blank, its legs 60 x 20 and 30 x 20, with a flange on the short inner edge
/// (y = 20, x 30…60) and then a field of round holes 2 across, every 4, margin 1: the leg beside
/// the flange's end holds holes level with its zone, and each hole is a cylinder of 0.8π through
/// the sheet, wherever it lies.
#[test]
fn perforated_sheet_round_holes_beside_a_flanges_end_are_cylinders_on_their_panel() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 20], [30, 20], [30, 40], [0, 40]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
    run(&mut s, "sheet.flange", json!({"edges": [[45, 20, 0.8]], "height": 10}));
    let before = run(&mut s, "component.properties", json!({}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "4", "margin": "1"}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let n = flat["perforations"][0]["count"].as_u64().unwrap();
    // [min x, max x, min y, max y] of the zone in the flat.
    let zone: Vec<f64> = (0..4).map(|k| flat["bend_zones"][0][k].as_f64().unwrap()).collect();
    let sheet = s.model.state().surface_sheets[0].shown();
    let holes = sheet.perforation_holes(&sheet.perforations[0]);
    assert_eq!(holes.len() as u64, n);
    let beside = holes.iter().filter(|c| (c.x + 1.0 < zone[0] || c.x - 1.0 > zone[1]) && c.y + 1.0 > zone[2] && c.y - 1.0 < zone[3]).count();
    assert!(beside > 0, "no hole beside the zone's end: {zone:?}");
    let result = run(&mut s, "component.properties", json!({}));
    let v = before["total"]["volume_mm3"].as_f64().unwrap() - n as f64 * 0.8 * std::f64::consts::PI;
    assert!((result["total"]["volume_mm3"].as_f64().unwrap() - v).abs() < 1e-9 * v, "{} vs {v}", result["total"]["volume_mm3"]);
}

/// A cut that leaves a piece of a bend's zone held by one panel leaves a tab, which lies flat with
/// that panel: a hole of a field made before the fold that lands on it is a cylinder through the
/// tab, not bent with the zone.
#[test]
fn perforated_sheet_hole_on_a_tab_a_cut_leaves_of_a_bend_is_a_cylinder_through_it() {
    // A 60 x 40 x 0.8 plate folded 90° at R 8 about x = 30, its zone x 23.4…36.6. Unfolded, a C
    // cut round x 23.4…31, y 4…12 (its arms 2 wide, opening onto the fixed panel) leaves that
    // piece of the zone held by the fixed panel alone: a tab. One hole of radius 1 at (27, 6).
    let fold = json!({"points": [[30, 0, 0], [30, 40, 0]], "angle": "90 deg", "radius": "8", "position": "centerline", "fixed": [5, 20, 0]});
    let made = |field: bool| {
        let mut s = Session::default();
        panel_blank(&mut s, 60.0, 40.0);
        if field {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Spot"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25.5, 4.5], "p1": [28.5, 7.5]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.perforate", json!({"diameter": 2, "pitch": 30, "margin": 0.5, "pattern": "square", "sketch": "Spot"}));
        }
        run(&mut s, "sheet.fold", fold.clone());
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
        let c = json!([[22, 2], [33, 2], [33, 14], [22, 14], [22, 12], [31, 12], [31, 4], [22, 4]]);
        run(&mut s, "sketch.line", json!({"points": c, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "C", "through_all": true, "direction": "symmetric", "operation": "cut"}));
        run(&mut s, "sheet.refold", json!({}));
        s
    };
    let (mut perforated, mut plain) = (made(true), made(false));
    assert!(perforated.model.state().surface_sheets[0].bends.iter().any(|b| !b.tabs.is_empty()), "the cut leaves a tab");
    assert_eq!(run(&mut perforated, "sheet.flat_pattern", json!({}))["perforations"][0]["count"], 1);
    // One cylinder of radius 1 through the fixed panel's plane, round (27, 6, 0.4).
    let (a, b) = (run(&mut perforated, "component.properties", json!({})), run(&mut plain, "component.properties", json!({})));
    let pi = std::f64::consts::PI;
    let (v0, a0) = (b["total"]["volume_mm3"].as_f64().unwrap(), b["total"]["area_mm2"].as_f64().unwrap());
    let v = v0 - 0.8 * pi;
    let area = a0 + 2.0 * pi * 0.8 - 2.0 * pi;
    let got = (a["total"]["volume_mm3"].as_f64().unwrap(), a["total"]["area_mm2"].as_f64().unwrap());
    assert!((got.0 - v).abs() < 1e-9 * v, "volume {} vs {v}", got.0);
    assert!((got.1 - area).abs() < 1e-9 * area, "area {} vs {area}", got.1);
    for (k, at) in [27.0, 6.0, 0.4].into_iter().enumerate() {
        let c0 = b["total"]["center_of_mass"][k].as_f64().unwrap();
        let want = (v0 * c0 - 0.8 * pi * at) / v;
        let got = a["total"]["center_of_mass"][k].as_f64().unwrap();
        assert!((got - want).abs() < 1e-8, "centre of mass {k}: {got} vs {want}");
    }
}

fn tensor_close(actual: &Value, want: [[f64; 3]; 3], rel: f64) {
    let got = tensor(actual);
    let scale = want.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() <= rel * scale, "{got:?} != {want:?}");
    }
}

/// #8095: a 10 × 20 × 30 mm steel box's inertia tensor about its centre of mass is
/// m (b² + c²) / 12 … on the diagonal, its principal axes are its edges, and turning its
/// placement turns the tensor with it.
#[test]
fn box_inertia_matches_the_closed_form_and_turns_with_its_placement() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Block", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    let r = run(&mut s, "component.properties", json!({"component": c["component"]}));
    let total = &r["total"];
    close(&total["bbox"]["max"][1], 20.0);
    let m = total["mass_g"].as_f64().unwrap();
    close(&total["mass_g"], 6000.0 * s.doc.density("Block") / 1000.0);
    let (a, b, h) = (10.0, 20.0, 30.0);
    let (ixx, iyy, izz) = (m * (b * b + h * h) / 12.0, m * (a * a + h * h) / 12.0, m * (a * a + b * b) / 12.0);
    tensor_close(&total["inertia_g_mm2"], [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]], 1e-9);
    tensor_close(&r["bodies"][0]["inertia_g_mm2"], [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]], 1e-9);
    // Smallest first: about the longest edge (z), largest about the shortest (x).
    for (k, want) in [izz, iyy, ixx].into_iter().enumerate() {
        assert!((total["principal_moments_g_mm2"][k].as_f64().unwrap() - want).abs() < 1e-9 * ixx, "{total}");
    }
    // Right-handed: z × y is −x.
    assert_eq!(total["principal_axes"], json!([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]));
    for (k, want) in [5.0, 10.0, 15.0].iter().enumerate() {
        close(&total["first_moment_g_mm"][k], m * want);
    }
    // A quarter turn about z swaps the x and y moments; the principal moments stay.
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}));
    let turned = run(&mut s, "component.properties", json!({"component": c["component"]}));
    tensor_close(&turned["total"]["inertia_g_mm2"], [[iyy, 0.0, 0.0], [0.0, ixx, 0.0], [0.0, 0.0, izz]], 1e-9);
    assert_eq!(turned["total"]["principal_moments_g_mm2"], total["principal_moments_g_mm2"]);
    let x_axis = &turned["total"]["principal_axes"][2];
    assert!(x_axis[0].as_f64().unwrap().abs() < 1e-9 && (x_axis[1].as_f64().unwrap().abs() - 1.0).abs() < 1e-9, "{turned}");
}

/// #8095: an assembly's tensor adds each placement's own about the shared centre of mass by
/// parallel axes, and `about` takes it about any point; a cylinder's comes from its
/// tessellation, close to m r² / 2 about its axis.
#[test]
fn assembly_inertia_adds_placements_by_parallel_axes_and_about_any_point() {
    let mut s = Session::default();
    let (component, _, body) = box_in(&mut s, "Block");
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
    let root = run(&mut s, "component.properties", json!({"component": "root", "about": [0, 0, 0]}));
    let total = &root["total"];
    let m = s.doc.density(&body);
    close(&total["mass_g"], 2.0 * m);
    // Each 10 mm cube: m (10² + 10²) / 12 on its diagonal; each sits 10 mm along x from (15, 5, 5).
    let own = m * 200.0 / 12.0;
    let at_centre = [[2.0 * own, 0.0, 0.0], [0.0, 2.0 * own + 2.0 * m * 100.0, 0.0], [0.0, 0.0, 2.0 * own + 2.0 * m * 100.0]];
    tensor_close(&total["inertia_g_mm2"], at_centre, 1e-9);
    // About the origin: the parallel-axis term of the whole mass at (15, 5, 5).
    let (mm, cv) = (2.0 * m, [15.0, 5.0, 5.0]);
    let c2: f64 = cv.iter().map(|x| x * x).sum();
    let at_origin = [0, 1, 2].map(|r| [0, 1, 2].map(|k| at_centre[r][k] + mm * (if r == k { c2 } else { 0.0 } - cv[r] * cv[k])));
    assert_eq!(total["inertia_about"]["point"], json!([0.0, 0.0, 0.0]));
    tensor_close(&total["inertia_about"]["inertia_g_mm2"], at_origin, 1e-9);
    assert!(total.get("inertia_about").is_some() && run(&mut s, "component.properties", json!({}))["total"].get("inertia_about").is_none());

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "body_name": "Pin"}));
    let r = run(&mut s, "component.properties", json!({}));
    let (m, r2) = (r["total"]["mass_g"].as_f64().unwrap(), 64.0);
    let i = tensor(&r["total"]["inertia_g_mm2"]);
    assert!((i[2][2] - m * r2 / 2.0).abs() < 1e-3 * m * r2 / 2.0, "{i:?}");
    assert!((i[0][0] - m * (3.0 * r2 + 100.0) / 12.0).abs() < 1e-3 * i[0][0], "{i:?}");
}

/// #8095: an open surface has no volume, so no tensor; the closed bodies beside it keep theirs.
#[test]
fn open_bodies_have_no_inertia_and_leave_the_closed_ones_alone() {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
        ("sketch.line", json!({"points": [[30, 0], [30, 40]], "ids": ["side"]})),
        ("sketch.finish", json!({})),
        ("surface.revolve", json!({"sketch": "Profile", "curves": ["side"], "axis": "y", "angle": "270 deg", "body_name": "Tube"})),
    ] {
        run(&mut s, command, params);
    }
    let open = run(&mut s, "component.properties", json!({"about": [1, 2, 3]}));
    assert_eq!(open["bodies"][0]["inertia_g_mm2"], Value::Null);
    for key in ["inertia_g_mm2", "principal_moments_g_mm2", "principal_axes"] {
        assert_eq!(open["total"][key], Value::Null, "{key}");
    }
    assert_eq!(open["total"]["inertia_about"]["inertia_g_mm2"], Value::Null);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Box"}));
    let both = run(&mut s, "component.properties", json!({}));
    let m = both["total"]["mass_g"].as_f64().unwrap();
    tensor_close(&both["total"]["inertia_g_mm2"], [[m * 200.0 / 12.0, 0.0, 0.0], [0.0, m * 200.0 / 12.0, 0.0], [0.0, 0.0, m * 200.0 / 12.0]], 1e-9);
}

#[test]
fn occurrence_properties_resolve_a_unique_part_beside_an_oversized_branch() {
    let mut s = Session::default();
    let bracket = run(&mut s, "component.create", json!({"name":"Bracket","grounded":false}))["occurrence"].as_u64().unwrap();
    let pin = run(&mut s, "component.create", json!({"name":"Pin","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":bracket,"translate":[2,3,8]}));
    let mut parent = 0;
    for _ in 0..20 {
        let group = s.doc_mut().add_component(None, parent).unwrap();
        s.doc_mut().add_occurrence(group, parent, solidcraft_doc::IDENTITY).unwrap();
        parent = group;
    }
    let cmd = "occurrence.properties";
    for (id, path) in [(bracket, vec![bracket]), (pin, vec![bracket, pin])] {
        let expected = run(&mut s, cmd, json!({"occurrence":id,"path":path}));
        assert!((expected["total"]["volume_mm3"].as_f64().unwrap() - 1000.0).abs() < 1e-6);
        assert_eq!(run(&mut s, cmd, json!({"occurrence":id})), expected);
    }
    // A change of the parent can make the same child ambiguous. Never pick a copy silently.
    let owner = s.doc.occurrences.iter().find(|o| o.id == bracket).unwrap().component;
    s.doc_mut().add_occurrence(owner, 0, solidcraft_doc::IDENTITY).unwrap();
    assert!(s.execute(cmd, &json!({"occurrence":pin})).is_err());
    assert!(s.execute(cmd, &json!({"occurrence":pin,"path":[bracket,pin]})).is_ok());
    assert!(s.execute("component.properties", &json!({"component":0})).is_err());
}

#[test]
fn compact_exponentially_instanced_assembly_refuses_partial_totals() {
    let mut s = Session::default();
    let mut last_occurrence = 0;
    // Only 17 component definitions and 34 occurrences, but over 100000 placements.
    for _ in 0..17 {
        let parent = s.active_component;
        let component = s.doc_mut().add_component(None, parent).unwrap();
        last_occurrence = s.doc_mut().add_occurrence(component, parent, solidcraft_doc::IDENTITY).unwrap();
        s.active_component = component;
    }
    for command in ["component.properties", "occurrence.properties"] {
        let error = s.execute(command, &json!({"component": 0, "occurrence": last_occurrence})).unwrap_err();
        assert!(error.to_string().contains("more than 100000 placements"), "{error}");
    }
}

#[test]
fn excessively_nested_assembly_refuses_partial_totals() {
    let mut s = Session::default();
    for _ in 0..65 {
        let parent = s.active_component;
        s.active_component = s.doc_mut().add_component(None, parent).unwrap();
    }
    let error = s.execute("component.properties", &json!({"component": 0})).unwrap_err();
    assert!(error.to_string().contains("deeper than 64 levels"), "{error}");
}

/// #532: a product BOM needs materials outside the built-in library (walnut, polypropylene,
/// rubber, leather). A user-defined material with its density is assigned like a built-in one
/// and sets the body's mass: a 10 mm walnut cube at 0.65 g/cm³ weighs 0.65 g.
#[test]
fn user_defined_material_sets_the_body_mass() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slat"}));
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "material.assign", json!({"bodies": ["Slat"], "material": "Walnut"}));
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Walnut", "{props}");
    close(&props["bodies"][0]["density_g_cm3"], 0.65);
    close(&props["total"]["mass_g"], 0.65);
}

/// A design file path in a fresh temporary folder (removed by the caller).
fn temp_design(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-user-material-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("design.solidcraft").to_string_lossy().to_string();
    (dir, path)
}

fn mass(s: &mut Session) -> Value {
    run(s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].clone()
}

/// #532: a design's own material is listed after the library, gives its bodies its look, and
/// can be edited (density and name: the bodies follow) and deleted; each step is undoable.
#[test]
fn user_defined_material_is_edited_renamed_and_deleted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pad"}));
    assert!(s.execute("material.edit", &json!({"material": "Rubber", "density_g_cm3": 1.2})).is_err(), "nothing to edit yet");
    let created = run(&mut s, "material.create", json!({"name": "Rubber", "density_g_cm3": 1.5, "color": "#1c1c1c"}));
    assert_eq!(created["appearance"]["color"], "#1c1c1c", "{created}");
    let list = run(&mut s, "material.list", json!({}));
    let materials = list["materials"].as_array().unwrap();
    assert_eq!(materials.len(), solidcraft_doc::MATERIALS.len() + 1);
    let rubber = materials.last().unwrap();
    assert_eq!((rubber["name"].as_str(), rubber["user"].as_bool()), (Some("Rubber"), Some(true)));

    // Assigned (in any case), it sets the mass and the body's colour.
    run(&mut s, "material.assign", json!({"bodies": ["Pad"], "material": "rubber"}));
    close(&mass(&mut s), 1.5);
    let pad = s.model.state().body("Pad").unwrap().clone();
    let grey = 28.0 / 255.0;
    assert_eq!(s.doc.body_color(&pad), Some([grey, grey, grey]));

    // A new density changes the mass; a new name carries the body with it.
    run(&mut s, "material.edit", json!({"material": "Rubber", "density_g_cm3": 1.2, "name": "Foot Rubber"}));
    close(&mass(&mut s), 1.2);
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Foot Rubber");
    run(&mut s, "edit.undo", json!({}));
    close(&mass(&mut s), 1.5);
    assert_eq!(s.doc.materials.get("Pad").map(String::as_str), Some("Rubber"));
    run(&mut s, "edit.redo", json!({}));

    // A material in use is not deleted unless its bodies get another one.
    let refused = s.execute("material.delete", &json!({"material": "Foot Rubber"})).unwrap_err().to_string();
    assert!(refused.contains("body `Pad`"), "{refused}");
    run(&mut s, "material.delete", json!({"material": "Foot Rubber", "replace": "Oak"}));
    close(&mass(&mut s), 0.75);
    assert!(s.doc.user_materials.is_empty());
    assert!(s.execute("material.assign", &json!({"bodies": ["Pad"], "material": "Foot Rubber"})).is_err());
    run(&mut s, "edit.undo", json!({}));
    close(&mass(&mut s), 1.2);
}

/// `opacity` alone makes a design material see-through and keeps the rest of its look: its
/// colour, or its library appearance. A material without a look, or a PBR look made translucent
/// without `pbr: null`, is refused with the fix, and the undo restores the look.
#[test]
fn user_defined_material_opacity_alone_keeps_its_look() {
    let mut s = Session::default();
    let look = |s: &Session, name: &str| s.doc.user_material(name).and_then(|m| m.appearance.clone());

    // A colour: the colour stays, under the material's new name too.
    run(&mut s, "material.create", json!({"name": "Rubber", "density_g_cm3": 1.5, "color": "#1c1c1c"}));
    let out = run(&mut s, "material.edit", json!({"material": "Rubber", "opacity": 0.4, "name": "Foot Rubber"}));
    assert_eq!((out["appearance"]["color"].as_str(), out["appearance"]["opacity"].as_f64()), (Some("#1c1c1c"), Some(0.4)), "{out}");
    let edited = look(&s, "Foot Rubber").unwrap();
    assert_eq!((edited.name.as_str(), edited.color, edited.opacity), ("Foot Rubber", [28, 28, 28], 0.4));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(look(&s, "Rubber").map(|l| (l.name, l.opacity)), Some(("Rubber".to_string(), 1.0)));

    // A library appearance: still that appearance, now see-through.
    run(&mut s, "material.create", json!({"name": "Shell", "density_g_cm3": 1.05, "appearance": "ABS - Red"}));
    run(&mut s, "material.edit", json!({"material": "Shell", "opacity": 0.5}));
    let red = solidcraft_doc::appearance::library("ABS - Red").unwrap();
    assert_eq!(look(&s, "Shell"), Some(solidcraft_doc::appearance::Look { opacity: 0.5, ..red.clone() }));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(look(&s, "Shell"), Some(red));

    // No look yet: the colour its bodies show depends on the theme, so the fix is named.
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    let before = s.doc.clone();
    for (cmd, p) in [
        ("material.edit", json!({"material": "Walnut", "opacity": 0.5})),
        ("material.create", json!({"name": "Mist", "density_g_cm3": 1, "opacity": 0.5})),
    ] {
        let refused = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(refused.contains("give `color` too"), "{cmd}: {refused}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "{cmd} changed the design");
    }

    // An opaque PBR look: translucent only with scalar shading, as with `appearance`.
    run(&mut s, "material.create", json!({"name": "Frame", "density_g_cm3": 7.85, "appearance": "Steel - Satin PBR"}));
    let refused = s.execute("material.edit", &json!({"material": "Frame", "opacity": 0.5})).unwrap_err().to_string();
    assert!(refused.contains("give `pbr: null` too"), "{refused}");
    run(&mut s, "material.edit", json!({"material": "Frame", "opacity": 1}));
    run(&mut s, "material.edit", json!({"material": "Frame", "opacity": 0.5, "pbr": null}));
    let steel = solidcraft_doc::appearance::library("Steel - Satin PBR").unwrap();
    assert_eq!(look(&s, "Frame"), Some(solidcraft_doc::appearance::Look { opacity: 0.5, pbr: None, ..steel }));
}

/// #532: names and densities are checked before anything changes.
#[test]
fn user_defined_material_refuses_bad_names_and_densities() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    let doc = s.doc.clone();
    for p in [
        json!({"name": "Steel", "density_g_cm3": 1.0}),
        json!({"name": "walnut", "density_g_cm3": 1.0}),
        json!({"name": "  ", "density_g_cm3": 1.0}),
        json!({"name": "x".repeat(129), "density_g_cm3": 1.0}),
        json!({"name": "Leather", "density_g_cm3": 0}),
        json!({"name": "Leather", "density_g_cm3": -1}),
        json!({"name": "Leather", "density_g_cm3": 1e9}),
        json!({"name": "Leather", "density_g_cm3": "heavy"}),
        json!({"name": "Leather"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "color": "#zzzzzz"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "appearance": "No Such Look"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "opacity": 0.5}),
    ] {
        assert!(s.execute("material.create", &p).is_err(), "{p}");
    }
    for p in [
        json!({"material": "Steel", "density_g_cm3": 1.0}),
        json!({"material": "Walnut", "name": "Oak"}),
        json!({"material": "Walnut", "density_g_cm3": 0}),
    ] {
        assert!(s.execute("material.edit", &p).is_err(), "{p}");
    }
    assert_eq!(*s.doc, *doc);
}

/// #532: a design's materials are saved with it: after reopening, the bodies keep their
/// material, its density and its look.
#[test]
fn user_defined_material_survives_save_and_reopen() {
    let (dir, path) = temp_design("saved");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Tab"}));
    run(&mut s, "material.create", json!({"name": "Leather", "density_g_cm3": 0.86, "appearance": "Rubber - Black"}));
    run(&mut s, "material.assign", json!({"bodies": ["Tab"], "material": "Leather"}));
    run(&mut s, "file.save", json!({"path": path}));
    assert!(s.doc.to_json().contains(&format!("\"{}\"", solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT))));

    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Leather", "{props}");
    close(&props["total"]["mass_g"], 0.86);
    assert_eq!(s.doc.material_look("Leather").map(|l| l.name), Some("Rubber - Black".to_string()));
    run(&mut s, "material.edit", json!({"material": "Leather", "density_g_cm3": 0.9}));
    close(&mass(&mut s), 0.9);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #532: designs from before user materials open unchanged: built-in assignments keep their
/// densities and a design without its own materials saves no `user_materials`. A damaged
/// file's unusable density falls back to the default instead of producing nonsense masses, and
/// the body reads as the default material.
#[test]
fn designs_without_user_materials_open_unchanged() {
    let (dir, path) = temp_design("legacy");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(legacy.get("user_materials").is_none());
    legacy["format"] = json!("solidcraft/16");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    close(&mass(&mut s), 7.85);
    assert!(s.doc.user_materials.is_empty());
    assert!(s.execute("material.delete", &json!({"material": "Steel"})).is_err(), "no design materials: nothing to delete");

    legacy["user_materials"] = json!([{"name": "Broken", "density": -3.0, "appearance": {"name": "Broken", "color": [1, 2, 3], "opacity": 9.0}}]);
    legacy["materials"] = json!({"Plate": "Broken"});
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    close(&mass(&mut s), solidcraft_doc::DEFAULT_DENSITY);
    // #4783: it reads as the material it weighs; the file's assignment is kept as it is.
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Default", "{props}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["bodies"][0]["material"], "Default", "{measured}");
    close(&measured["bodies"][0]["density_g_cm3"], solidcraft_doc::DEFAULT_DENSITY);
    assert_eq!(s.doc.materials.get("Plate").map(String::as_str), Some("Broken"));
    assert_eq!(s.doc.material_look("Broken").map(|l| l.opacity), Some(1.0));
    // Assigning the default material, in any case, clears the damaged assignment.
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "default"}));
    assert!(!s.doc.materials.contains_key("Plate"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #532: configuration material cells take a design's own material and follow its rename.
#[test]
fn configurations_switch_to_a_user_defined_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slat"}));
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "config.configure", json!({"materials": ["Slat"]}));
    run(&mut s, "config.row", json!({"name": "Walnut", "values": {"material:Slat": "walnut"}}));
    run(&mut s, "config.activate", json!({"row": "Walnut"}));
    close(&mass(&mut s), 0.65);
    // A row of the default material, in any case, clears the assignment.
    run(&mut s, "config.row", json!({"name": "Plain", "values": {"material:Slat": "default"}}));
    run(&mut s, "config.activate", json!({"row": "Plain"}));
    assert!(!s.doc.materials.contains_key("Slat"));
    run(&mut s, "material.edit", json!({"material": "Walnut", "name": "Black Walnut"}));
    run(&mut s, "config.activate", json!({"row": "Default"}));
    run(&mut s, "config.activate", json!({"row": "Walnut"}));
    assert_eq!(s.doc.materials.get("Slat").map(String::as_str), Some("Black Walnut"));
    run(&mut s, "material.delete", json!({"material": "Black Walnut", "replace": "Default"}));
    assert!(!s.doc.materials.contains_key("Slat"));
}

/// #8706: Properties of a large assembly took minutes because every placed copy of a body was
/// transformed and measured again (three fine tessellations each). Every placement of a body now
/// reuses one measurement of it: 41 placements measure no placed copy afresh and tessellate
/// each distinct body's inertia spread (#8095) once, exactly as one placement does, and the
/// answer is the same when measured again.
#[test]
fn repeated_placements_reuse_one_measurement_of_their_body() {
    let mut s = Session::default();
    let (component, _, _) = box_in(&mut s, "Block");
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    for i in 1..40 {
        run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20 * i, 0, 0]}));
    }
    let turned = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 50, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": turned["occurrence"], "translate": [0, 0, 0], "axis": [1, 1, 1], "angle": "30 deg"}));
    let first = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(first["body_count"], 82, "{first}");
    let (again, all) = super::work::capture(|| run(&mut s, "component.properties", json!({"component": "root"})));
    assert_eq!(first, again);
    let (block, one) = super::work::capture(|| run(&mut s, "occurrence.properties", json!({"occurrence": turned["occurrence"]})));
    // Before, every placed copy was transformed and tessellated afresh (82 here); now no copy
    // is, and the work is the same for 41 placements as for one: one spread per distinct body.
    let per_body = super::work::Work { placed_measures: 0, spreads: 2 };
    assert_eq!(all, per_body, "41 placements");
    assert_eq!(one, per_body, "one placement");
    close(&first["total"]["volume_mm3"], 41.0 * block["total"]["volume_mm3"].as_f64().unwrap());
}

/// #8706: a body measured where a rigid placement puts it, from its own measurement, matches its
/// placed copy measured afresh: volume, area, centre and counts, and the box (to the chord of
/// the meshes it is taken from) also when the placement turns it off the axes.
#[test]
fn a_placed_body_measures_as_its_placed_copy() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5}));
    let state = s.model.state();
    let placements = [
        solidcraft_doc::IDENTITY,
        solidcraft_doc::rigid(Vec3::new(5.0, -3.0, 7.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2),
        solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 1.0, 1.0), 0.5),
    ];
    for body in &state.bodies {
        for m in placements {
            let fast = super::measure_placed(body, m).unwrap();
            let placed = solidcraft_kernel::transform_matrix(&body.body, m).unwrap();
            let slow = solidcraft_kernel::measure(&placed).unwrap();
            let near = |a: f64, b: f64, tol: f64| assert!((a - b).abs() <= tol * b.abs().max(1.0), "{} {a} != {b}", body.name);
            near(fast.volume, slow.volume, 1e-4);
            near(fast.area, slow.area, 1e-4);
            assert!((fast.centroid - slow.centroid).len() < 1e-3, "{} centre {:?} != {:?}", body.name, fast.centroid, slow.centroid);
            let box_near = (fast.bbox.min - slow.bbox.min).len() < 0.05 && (fast.bbox.max - slow.bbox.max).len() < 0.05;
            assert!(box_near, "{} box {:?} != {:?}", body.name, fast.bbox, slow.bbox);
            assert_eq!((fast.faces, fast.edges, fast.vertices), (slow.merged.faces, slow.merged.edges, slow.merged.vertices));
            assert_eq!(fast.closed, crate::cmd::inspect::encloses_volume(&placed));
        }
    }
}

/// #8706: a window waiting for the properties sees how many bodies are measured and can stop the
/// measuring part way.
#[test]
fn a_watcher_sees_the_bodies_measured_and_can_stop_them() {
    use std::sync::Arc;
    let mut s = Session::default();
    let (component, _, _) = box_in(&mut s, "Block");
    for i in 1..4 {
        run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20 * i, 0, 0]}));
    }
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    let r = solidcraft_doc::progress::watch(progress.clone(), || s.execute("component.properties", &json!({"component": "root"})));
    assert_eq!(r.unwrap()["body_count"], 4);
    assert_eq!(progress.work(), Some(("measuring", 4, 4)));
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("component.properties", &json!({"component": "root"})));
    assert!(stopped.unwrap_err().to_string().contains("cancelled"));
}

/// Parallel body measurement and off-axis placement bounding in `component.properties` produce
/// bit-for-bit identical physical properties (totals, tensors, per-body figures and order)
/// compared to measuring every body sequentially beforehand.
#[test]
fn parallel_component_properties_matches_sequential_bit_for_bit() {
    let build = || -> Session {
        let mut s = Session::default();
        for i in 0..10u32 {
            run(&mut s, "component.activate", json!({"component": "root"}));
            let c = run(&mut s, "component.create", json!({"name": format!("Part{i:02}"), "grounded": false}));
            let len = 8.0 + f64::from(i) * 2.0;
            if i % 2 == 0 {
                run(&mut s, "solid.box", json!({"length": len, "width": 10, "height": 6, "corner": [0, 0, 0]}));
            } else {
                run(&mut s, "solid.cylinder", json!({"radius": 3.0 + f64::from(i) * 0.25, "height": len}));
            }
            let body = s.model.state().bodies.last().unwrap().name.clone();
            let material = if i % 3 == 0 { "Steel" } else { "Aluminum" };
            run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
            // Off-axis rotation on several placements exercises parallel per-placement exact bounds.
            let angle = if i % 2 == 1 { "30 deg" } else { "90 deg" };
            run(
                &mut s,
                "occurrence.move",
                json!({"occurrence": c["occurrence"], "translate": [f64::from(i) * 25.0, f64::from(i) * 5.0, 0], "axis": [0, 1, 1], "angle": angle}),
            );
            if i < 4 {
                let copy = run(&mut s, "occurrence.copy", json!({"component": c["component"], "translate": [0, 60, 0]}));
                run(&mut s, "occurrence.move", json!({"occurrence": copy["occurrence"], "axis": [1, 0, 1], "angle": "25 deg"}));
            }
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        s
    };

    // Cold session: component.properties measures all distinct bodies and off-axis placements in parallel.
    let mut par_session = build();
    let par = run(&mut par_session, "component.properties", json!({"component": "root", "about": [10, 20, 30]}));

    // Fresh session where every body is measured sequentially before component.properties runs.
    let mut seq_session = build();
    {
        let st = seq_session.model.state();
        for b in &st.bodies {
            let _ = b.measure().unwrap();
            let _ = b.is_closed();
        }
    }
    let seq = run(&mut seq_session, "component.properties", json!({"component": "root", "about": [10, 20, 30]}));

    assert_eq!(par["body_count"], 14);
    assert_eq!(par, seq, "parallel component.properties must match sequential output bit-for-bit");
}

#[test]
fn body_visual_style_applies_and_clears_a_selection_in_one_undo_step() {
    use solidcraft_doc::BodyVisualStyle::{Shaded, Wireframe};
    let mut s = Session::default();
    for (name, x) in [("Plate", 0), ("Cover", 20)] {
        run(&mut s, "solid.box", json!({"length":10,"width":8,"height":3,"corner":[x,0,0],"body_name":name,"operation":"new"}));
    }
    let cmd = "body.visual_style";
    run(&mut s, cmd, json!({"body":"Cover","style":"shaded"}));
    assert_eq!(s.doc.body_visual_styles.len(), 1);
    let before = s.undo.len();
    let both = json!({"bodies":["Cover","Plate"],"style":"wireframe"});
    assert_eq!(run(&mut s, cmd, both.clone()), both);
    assert_eq!(s.doc.body_visual_styles["Cover"], Wireframe);
    assert_eq!(s.doc.body_visual_styles["Plate"], Wireframe);
    assert_eq!(s.undo.len(), before + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.body_visual_styles["Cover"], Shaded);
    assert!(!s.doc.body_visual_styles.contains_key("Plate"));
    // Neither repeated style nor an already inherited choice may discard redo.
    run(&mut s, cmd, json!({"body":"Cover","style":"shaded"}));
    run(&mut s, cmd, json!({"body":"Plate","style":"inherit"}));
    assert_eq!(s.undo.len(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.body_visual_styles["Plate"], Wireframe);
    let clear = json!({"bodies":["Cover","Plate"],"style":"inherit"});
    assert_eq!(run(&mut s, cmd, clear.clone()), clear);
    assert!(s.doc.body_visual_styles.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.body_visual_styles["Cover"], Wireframe);
    assert_eq!(s.doc.body_visual_styles["Plate"], Wireframe);
}

#[test]
fn body_visual_style_on_a_placed_name_updates_the_definition() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"K"}));
    run(&mut s, "solid.box", json!({"body_name":"KB","length":10,"width":10,"height":10}));
    run(&mut s, "occurrence.copy", json!({"component":"K","translate":[30,0,0]}));
    let r = run(&mut s, "body.visual_style", json!({"body":"KB (K:2)","style":"wireframe"}));
    assert_eq!(r["bodies"], json!(["KB"]));
    assert_eq!(s.doc.body_visual_styles["KB"], solidcraft_doc::BodyVisualStyle::Wireframe);
}

#[test]
fn body_visual_style_rejects_bad_names_and_styles_before_any_change() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":8,"height":3,"body_name":"Plate"}));
    let cmd = "body.visual_style";
    run(&mut s, cmd, json!({"body":"Plate","style":"wireframe"}));
    let before = (s.doc.to_json(), s.undo.len());
    for bad in [
        json!({"body":"Plate"}),
        json!({"body":"Plate","style":null}),
        json!({"body":"Plate","style":"ghost"}),
        json!({"style":"inherit"}),
        json!({"bodies":[],"style":"inherit"}),
        json!({"body":"Plate","bodies":["Plate"],"style":"inherit"}),
        json!({"body":false,"bodies":["Plate"],"style":"inherit"}),
        json!({"bodies":["Plate",2],"style":"inherit"}),
        json!({"bodies":["Plate","Missing"],"style":"inherit"}),
    ] {
        assert!(s.execute(cmd, &bad).is_err(), "{bad}");
        assert_eq!((s.doc.to_json(), s.undo.len()), before, "{bad}");
    }
}

/// Edge Lines (#21975): one body, an overlay label on a plate, is drawn without its edge lines
/// while the plate keeps its own. The setting is saved, follows a rename, is undone in one step
/// and is refused for a body that isn't there.
#[test]
fn a_body_hides_its_edge_lines_and_the_others_keep_theirs() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 2, "center": [0, 0, 1], "body_name": "Plate", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 24, "height": 0.1, "center": [0, 0, 2.05], "body_name": "Label", "operation": "new"}));
    let out = run(&mut s, "body.edge_lines", json!({"body": "Label", "show": false}));
    assert_eq!(out, json!({"bodies": ["Label"], "show": false}));
    assert_eq!(s.doc.edgeless_bodies.iter().collect::<Vec<_>>(), ["Label"], "the plate keeps its edge lines");
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert!(reopened.edgeless_bodies.contains("Label"), "saved in the design");
    run(&mut s, "body.rename", json!({"body": "Label", "name": "Badge"}));
    assert_eq!(s.doc.edgeless_bodies.iter().collect::<Vec<_>>(), ["Badge"], "follows the rename");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.edgeless_bodies.is_empty(), "one undo puts the edges back");
    run(&mut s, "body.edge_lines", json!({"bodies": ["Plate", "Label"], "show": false}));
    run(&mut s, "body.edge_lines", json!({"bodies": ["Plate", "Label"]}));
    assert!(s.doc.edgeless_bodies.is_empty(), "show defaults to true");
    for bad in [
        json!({}),
        json!({"body": "Nope", "show": false}),
        json!({"body": "Plate", "bodies": ["Plate"]}),
        json!({"bodies": []}),
        json!({"body": "Plate", "show": "no"}),
    ] {
        assert!(s.execute("body.edge_lines", &bad).is_err(), "{bad}");
    }
}

/// A body left out of the mass (`body.mass`), such as a cable drawn along its route, keeps its
/// material and look but weighs nothing: the component and the assembly weigh what they did
/// without it, with the same centre of mass, and Measure gives it 0 g. Saved in the design, kept
/// across a rename, one undo step; refused without a body or a yes or no.
#[test]
fn a_body_left_out_of_the_mass_weighs_nothing() {
    let mut s = Session::default();
    let (component, _, _) = box_at(&mut s, "Link", 0.0);
    let assembly_kg = |s: &mut Session| -> f64 {
        let r = run(s, "assembly.mass_properties", json!({}));
        r["occurrences"].as_array().unwrap().iter().filter_map(|o| o["mass"]["mass_kg"].as_f64()).sum()
    };
    let without = run(&mut s, "component.properties", json!({"component": component}));
    let assembly_without = assembly_kg(&mut s);
    run(&mut s, "solid.box", json!({"length": 40, "width": 2, "height": 2, "corner": [20, 0, 0], "body_name": "Cable", "operation": "new"}));
    run(&mut s, "material.assign", json!({"bodies": ["Cable"], "material": "Steel"}));
    let with = run(&mut s, "component.properties", json!({"component": component}));
    let cable_g = 160.0 * s.doc.density("Cable") / 1000.0;
    close(&with["total"]["mass_g"], without["total"]["mass_g"].as_f64().unwrap() + cable_g);

    let out = run(&mut s, "body.mass", json!({"body": "Cable", "include": false}));
    assert_eq!(out, json!({"bodies": ["Cable"], "include": false}));
    let left_out = run(&mut s, "component.properties", json!({"component": component}));
    close(&left_out["total"]["mass_g"], without["total"]["mass_g"].as_f64().unwrap());
    for axis in 0..3 {
        close(&left_out["total"]["center_of_mass"][axis], without["total"]["center_of_mass"][axis].as_f64().unwrap());
    }
    assert!((assembly_kg(&mut s) - assembly_without).abs() < 1e-12, "the assembly weighs what it did without the cable");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Cable"]}));
    assert_eq!((measured["bodies"][0]["material"].as_str(), measured["bodies"][0]["mass_g"].as_f64()), (Some("Steel"), Some(0.0)), "{measured}");

    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert!(!reopened.adds_mass("Cable") && reopened.adds_mass("Cable2"), "saved in the design");
    run(&mut s, "body.rename", json!({"body": "Cable", "name": "Tendon"}));
    assert_eq!(s.doc.massless_bodies.iter().collect::<Vec<_>>(), ["Tendon"], "follows the rename");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.massless_bodies.is_empty(), "one undo counts it again");
    run(&mut s, "body.mass", json!({"component": component, "include": false}));
    assert_eq!(s.doc.massless_bodies.len(), 2, "a component sets all its own bodies");
    run(&mut s, "body.mass", json!({"bodies": ["Cable"], "include": true}));
    assert!(s.doc.adds_mass("Cable"));
    let before = s.doc.to_json();
    for bad in [
        json!({"include": false}),
        json!({"body": "Cable"}),
        json!({"body": "Cable", "include": "no"}),
        json!({"body": "Nope", "include": false}),
        json!({"body": "Cable", "bodies": ["Cable"], "include": false}),
        json!({"bodies": [], "include": false}),
        json!({"body": 42, "component": component, "include": false}),
    ] {
        assert!(s.execute("body.mass", &bad).is_err(), "{bad}");
    }
    assert_eq!(s.doc.to_json(), before);
}

/// A body given a mass (`body.mass`'s `mass`, kg) weighs that, not its volume times its
/// material's density, wherever mass is worked out: component and assembly properties, Measure,
/// the bill of materials, and the URDF, MJCF and OpenUSD exports. Its centre of mass stays its
/// shape's and its inertia scales by the same factor; it keeps its material. `null` takes the
/// mass off. Saved in the design, kept across a rename; refused for several bodies, below or at
/// 0, and with `include: false`.
#[test]
fn a_body_given_a_mass_weighs_it() {
    let mut s = Session::default();
    let (component, _, body) = box_at(&mut s, "Link", 0.0);
    let before = run(&mut s, "component.properties", json!({"component": component}));
    let m0 = before["total"]["mass_g"].as_f64().unwrap();
    let out = run(&mut s, "body.mass", json!({"body": body, "mass": 0.25}));
    assert_eq!(out, json!({"bodies": [body], "include": true, "mass": 0.25}));
    let given = run(&mut s, "component.properties", json!({"component": component}));
    close(&given["total"]["mass_g"], 250.0);
    for axis in 0..3 {
        close(&given["total"]["center_of_mass"][axis], before["total"]["center_of_mass"][axis].as_f64().unwrap());
    }
    let scaled = tensor(&before["total"]["inertia_g_mm2"]).map(|row| row.map(|x| x * 250.0 / m0));
    tensor_close(&given["total"]["inertia_g_mm2"], scaled, 1e-9);
    let assembly = run(&mut s, "assembly.mass_properties", json!({}));
    let kg: f64 = assembly["occurrences"].as_array().unwrap().iter().filter_map(|o| o["mass"]["mass_kg"].as_f64()).sum();
    assert!((kg - 0.25).abs() < 1e-12, "{assembly}");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": [body]}));
    close(&measured["bodies"][0]["mass_g"], 250.0);
    assert_eq!(measured["bodies"][0]["material"].as_str(), Some(s.doc.body_material(&body).as_str()), "it keeps its material");
    // URDF and MJCF weigh it as given.
    let mjcf = solidcraft_io::mjcf(&s.doc, &s.doc.painted(&s.model.state()), "t").unwrap().xml;
    assert!(mjcf.contains("mass=\"0.25\""), "{mjcf}");
    // OpenUSD physics writes it as the link's mass.
    let dir = std::env::temp_dir().join(format!("solidcraft-body-mass-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("link.usda");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let usd = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let line = usd.lines().find(|l| l.contains("float physics:mass = ")).unwrap_or_else(|| panic!("{usd}"));
    let written: f64 = line.rsplit('=').next().unwrap().trim().parse().unwrap();
    assert!((written - 0.25).abs() < 1e-6, "{line}");

    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.body_mass(&body), Some(0.25), "saved in the design");
    run(&mut s, "body.rename", json!({"body": body, "name": "Block"}));
    assert_eq!(s.doc.body_mass("Block"), Some(0.25), "follows the rename");
    let before_refusals = s.doc.to_json();
    for bad in [
        json!({"bodies": ["Block"], "mass": 1.0}),
        json!({"component": component, "mass": 1.0}),
        json!({"body": "Block", "mass": 0.0}),
        json!({"body": "Block", "mass": -1.0}),
        json!({"body": "Block", "mass": "heavy"}),
        json!({"body": "Block", "mass": 1.0, "include": false}),
    ] {
        assert!(s.execute("body.mass", &bad).is_err(), "{bad}");
    }
    assert_eq!(s.doc.to_json(), before_refusals);
    let cleared = run(&mut s, "body.mass", json!({"body": "Block", "mass": null}));
    assert_eq!(cleared, json!({"bodies": ["Block"], "include": true}));
    close(&run(&mut s, "component.properties", json!({"component": component}))["total"]["mass_g"], m0);
}

/// A magnet's or a wood's own directions in the design `s`, as `inspect.measure` gives them.
fn directions(s: &mut Session, body: &str) -> [Option<[f64; 3]>; 3] {
    let row = run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0].clone();
    ["1", "2", "3"].map(|axis| row["material_axes"].get(axis).map(|v| serde_json::from_value::<[f64; 3]>(v.clone()).unwrap()))
}

#[track_caller]
fn lies(s: &mut Session, body: &str, want: [Option<[f64; 3]>; 3]) {
    let got = directions(s, body);
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
    let same = got.iter().zip(want).all(|(a, b)| match (a, b) {
        (Some(a), Some(b)) => near(*a, b),
        (a, b) => a.is_none() && b.is_none(),
    });
    assert!(same, "{body}: {got:?}, not {want:?}");
}

const X: Option<[f64; 3]> = Some([1.0, 0.0, 0.0]);
const Y: Option<[f64; 3]> = Some([0.0, 1.0, 0.0]);
const Z: Option<[f64; 3]> = Some([0.0, 0.0, 1.0]);
const UNSAID: [Option<[f64; 3]>; 3] = [None; 3];

/// `material.assign` says which way the material's own axes lie in each body (#26492): two magnets
/// of one card along X and Z, each with its own directions, saved with the design.
#[test]
fn a_material_lies_in_each_body_as_it_is_told() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "NdFeB", "density_g_cm3": 7.5}));
    let (_, _, a) = box_at(&mut s, "Along X", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, _, b) = box_at(&mut s, "Along Z", 50.0);
    let one = run(&mut s, "material.assign", json!({"bodies": [a], "material": "NdFeB", "axes": {"3": [2, 0, 0]}}));
    assert_eq!(one, json!({"bodies": [a], "material": "NdFeB", "axes": {"3": [1.0, 0.0, 0.0]}}));
    let two = run(&mut s, "material.assign", json!({"bodies": [b], "material": "NdFeB", "axes": {"3": [0, 0, 1], "1": [1, 0, 0]}}));
    assert_eq!(two["axes"], json!({"1": [1.0, 0.0, 0.0], "2": [0.0, 1.0, 0.0], "3": [0.0, 0.0, 1.0]}), "right-handed");
    lies(&mut s, &a, [None, None, X]);
    lies(&mut s, &b, [X, Y, Z]);

    // Refused, with nothing changed.
    let before = s.doc.to_json();
    for (axes, why) in [
        (json!({"4": [0, 0, 1]}), "1, 2 and 3"),
        (json!({"3": [0, 0, 0]}), "length"),
        (json!({"3": [0, 1]}), "direction"),
        (json!({"3": "z"}), "direction"),
        (json!({"3": [0, null, 1]}), "direction"),
        (json!([0, 0, 1]), "axis number"),
        (json!({"1": [1, 0, 0], "3": [1, 0, 1]}), "right angles"),
        (json!({"1": [1, 0, 0], "2": [0, 1, 0], "3": [0, 1, 1]}), "right angles"),
    ] {
        let error = s.execute("material.assign", &json!({"bodies": [a], "material": "NdFeB", "axes": axes})).unwrap_err().to_string();
        assert!(error.contains(why), "{axes}: {error}");
    }
    assert_eq!(s.doc.to_json(), before);

    // Saved with the design, and they follow the names of the body and of the material.
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.material_axes, s.doc.material_axes);
    run(&mut s, "body.rename", json!({"body": a, "name": "Magnet"}));
    run(&mut s, "material.edit", json!({"material": "NdFeB", "name": "NdFeB N42"}));
    lies(&mut s, "Magnet", [None, None, X]);

    // Kept while the material is, gone with it, and taken away with null.
    run(&mut s, "material.assign", json!({"bodies": ["Magnet", b], "material": "NdFeB N42"}));
    lies(&mut s, "Magnet", [None, None, X]);
    run(&mut s, "material.assign", json!({"bodies": ["Magnet"], "material": "Aluminum"}));
    lies(&mut s, "Magnet", UNSAID);
    run(&mut s, "edit.undo", json!({}));
    lies(&mut s, "Magnet", [None, None, X]);
    run(&mut s, "material.assign", json!({"bodies": ["Magnet"], "material": "Aluminum"}));
    run(&mut s, "material.assign", json!({"bodies": ["Magnet"], "material": "NdFeB N42"}));
    lies(&mut s, "Magnet", UNSAID);
    run(&mut s, "material.assign", json!({"bodies": [b], "material": "NdFeB N42", "axes": null}));
    lies(&mut s, &b, UNSAID);
    assert!(s.doc.material_axes.is_empty());

    // A configuration makes it of another material; given the first one again there, it was not
    // kept, and has no directions.
    run(&mut s, "material.assign", json!({"bodies": [b], "material": "NdFeB N42", "axes": {"3": [0, 0, 1]}}));
    run(&mut s, "config.configure", json!({"materials": [b]}));
    run(&mut s, "config.row", json!({"name": "Light", "values": {format!("material:{b}"): "Aluminum"}}));
    run(&mut s, "config.activate", json!({"row": "Light"}));
    lies(&mut s, &b, UNSAID);
    run(&mut s, "material.assign", json!({"bodies": [b], "material": "NdFeB N42"}));
    lies(&mut s, &b, UNSAID);
}

/// The directions turn with the body: moved in the timeline, placed turned, moved to another
/// component, copied as a part, cut in two and with its history removed.
#[test]
fn a_materials_directions_turn_with_the_body() {
    let mut s = Session::default();
    let (part, occurrence, body) = box_at(&mut s, "Grip", 0.0);
    // Along X; the grain across the height.
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel", "axes": {"1": [1, 0, 0], "3": [0, 0, 1]}}));
    run(&mut s, "solid.move", json!({"bodies": [body], "axis": [0, 0, 1], "angle": "90 deg"}));
    let minus = |v: Option<[f64; 3]>| v.map(|v| v.map(|c| -c));
    lies(&mut s, &body, [Y, minus(X), Z]);
    run(&mut s, "body.remove_history", json!({"body": body}));
    lies(&mut s, &body, [Y, minus(X), Z]);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg"}));
    let placed = [Z, minus(X), minus(Y)];
    lies(&mut s, &body, placed);

    // Given again as it stands placed, it is the same.
    let saved = s.doc.material_axes.clone();
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel", "axes": {"1": [0, 0, 1], "2": [-1, 0, 0]}}));
    lies(&mut s, &body, placed);
    let turned = |axes: &std::collections::BTreeMap<String, solidcraft_doc::material_axes::BodyMaterialAxes>| axes[&body].first.unwrap();
    assert!(turned(&saved).iter().zip(turned(&s.doc.material_axes)).all(|(a, b)| (a - b).abs() < 1e-9));

    // A second placement has its own, and a separate copy of the part takes them along.
    let copy = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}))["component"].as_u64().unwrap();
    let state = s.model.state();
    let copied = state.bodies.iter().find(|b| s.doc.model_body_component(b) == copy).unwrap().name.clone();
    drop(state);
    let own = s.doc.material_axes.get(&copied).cloned();
    assert!(own.is_some(), "{:?}", s.doc.material_axes);

    // Moved to another component it stays as it lies, and so does each piece of it.
    run(&mut s, "component.activate", json!({"component": 0}));
    let home = run(&mut s, "component.create", json!({"name": "Home", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": home["occurrence"], "axis": [0, 1, 0], "angle": "30 deg"}));
    run(&mut s, "component.move_bodies", json!({"bodies": [body], "component": home["component"]}));
    lies(&mut s, &body, placed);
    let split = run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [-5, 0, 5], "normal": [1, 0, 0]}}));
    let piece = split["created_bodies"].as_array().unwrap().iter().filter_map(Value::as_str).find(|b| *b != body).unwrap().to_string();
    lies(&mut s, &piece, placed);
    lies(&mut s, &body, placed);

    // Default can have directions too, and nothing else that a piece would take.
    let mut s = Session::default();
    let (_, _, body) = box_at(&mut s, "Bar", 0.0);
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Default", "axes": {"3": [1, 0, 0]}}));
    let split = run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}));
    for piece in split["created_bodies"].as_array().unwrap().iter().filter_map(Value::as_str) {
        lies(&mut s, piece, [None, None, X]);
    }
    lies(&mut s, &body, [None, None, X]);
}

/// A copy saved without its history makes each body where it is now: its material lies as it did.
#[test]
fn a_materials_directions_stay_in_a_copy_without_history() {
    let mut s = Session::default();
    let (_, occurrence, body) = box_at(&mut s, "Grip", 0.0);
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Brass", "axes": {"3": [1, 0, 0]}}));
    run(&mut s, "solid.move", json!({"bodies": [body], "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg"}));
    lies(&mut s, &body, [None, None, Z]);
    let (dir, _) = temp_design("axes-flat");
    let path = dir.join("flat.sc");
    for history in [true, false] {
        run(&mut s, "file.package", json!({"path": path, "keep_history": history}));
        let mut copy = Session::default();
        run(&mut copy, "doc.open", json!({"path": path}));
        lies(&mut copy, &body, [None, None, Z]);
        std::fs::remove_file(&path).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The mirror image of a body weighs what the body is given, or nothing when it is left out.
#[test]
fn a_mirrored_copy_takes_the_mass_of_its_body() {
    let mut s = Session::default();
    let (_, _, body) = box_at(&mut s, "Link", 20.0);
    let mut mirrored_g = |choice: Value| {
        run(&mut s, "body.mass", choice);
        let reply = run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "YZ"}));
        let id = reply["feature"].as_u64().unwrap();
        let state = s.model.state();
        let copy = state.bodies.iter().find(|b| b.feature == id).unwrap().name.clone();
        assert_ne!(copy, body);
        (run(&mut s, "inspect.measure", json!({"bodies": [copy]}))["bodies"][0]["mass_g"].clone(), s.doc.adds_mass(&copy))
    };
    let (mass, counted) = mirrored_g(json!({"body": body, "mass": 2.93}));
    close(&mass, 2930.0);
    assert!(counted);
    let (_, counted) = mirrored_g(json!({"body": body, "include": false}));
    assert!(!counted, "left out as its body is");
}

/// A mesh body shows its triangle edges when set to, the other bodies keep their look, and a
/// solid is refused: it has no triangles of its own. Saved in the design, kept across a rename,
/// one undo step.
#[test]
fn a_mesh_body_shows_its_triangle_edges_when_set_to() {
    let mut s = crate::tests::mesh_convert::imported_box();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [40, 0, 5], "body_name": "Block", "operation": "new"}));
    assert!(s.doc.triangle_edge_bodies.is_empty(), "off unless set");
    let out = run(&mut s, "body.triangle_edges", json!({"body": "Mesh"}));
    assert_eq!(out, json!({"bodies": ["Mesh"], "show": true}), "show defaults to true");
    assert_eq!(s.doc.triangle_edge_bodies.iter().collect::<Vec<_>>(), ["Mesh"]);
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert!(reopened.triangle_edge_bodies.contains("Mesh"), "saved in the design");
    run(&mut s, "body.rename", json!({"body": "Mesh", "name": "Scan"}));
    assert_eq!(s.doc.triangle_edge_bodies.iter().collect::<Vec<_>>(), ["Scan"], "follows the rename");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.triangle_edge_bodies.is_empty(), "one undo takes them off again");
    run(&mut s, "body.triangle_edges", json!({"bodies": ["Mesh"], "show": true}));
    run(&mut s, "body.triangle_edges", json!({"bodies": ["Mesh"], "show": false}));
    assert!(s.doc.triangle_edge_bodies.is_empty());
    let before = s.doc.to_json();
    for bad in [
        json!({}),
        json!({"body": "Nope"}),
        json!({"body": "Block"}),
        json!({"bodies": ["Mesh", "Block"]}),
        json!({"body": "Mesh", "bodies": ["Mesh"]}),
        json!({"bodies": []}),
        json!({"body": "Mesh", "show": "no"}),
    ] {
        assert!(s.execute("body.triangle_edges", &bad).is_err(), "{bad}");
    }
    assert_eq!(s.doc.to_json(), before, "a refused call sets nothing");
    let refused = s.execute("body.triangle_edges", &json!({"body": "Block"})).unwrap_err().to_string();
    assert!(refused.contains("not a mesh body"), "{refused}");
}

/// A body named as another placement of its part shows it is the part's own body, set once for
/// every placement.
#[test]
fn a_body_on_another_placement_is_set_as_its_parts_body() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "K"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Lid"}));
    crate::tests::insert_mesh_box(&mut s, "Scan");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]}));
    let r = run(&mut s, "body.edge_lines", json!({"bodies": ["Lid (K:2)", "Lid"], "show": false}));
    assert_eq!(r["bodies"], json!(["Lid"]), "{r}");
    assert_eq!(s.doc.edgeless_bodies.iter().collect::<Vec<_>>(), ["Lid"]);
    run(&mut s, "body.edge_lines", json!({"body": "Lid (K:2)"}));
    assert!(s.doc.edgeless_bodies.is_empty(), "shown again from the copy");
    // The imported mesh is in a component of its own inside K.
    let scan = s.world_state().unwrap().bodies.iter().find(|b| b.definition_name() == "Scan" && b.name != "Scan").map(|b| b.name.clone()).unwrap();
    run(&mut s, "body.triangle_edges", json!({"body": scan}));
    assert_eq!(s.doc.triangle_edge_bodies.iter().collect::<Vec<_>>(), ["Scan"]);
    run(&mut s, "body.mass", json!({"body": "Lid (K:2)", "include": false}));
    assert_eq!(s.doc.massless_bodies.iter().collect::<Vec<_>>(), ["Lid"]);
    for command in ["body.edge_lines", "body.triangle_edges"] {
        let e = s.execute(command, &json!({"body": "Lid (K:9)"})).unwrap_err().to_string();
        assert!(e.contains("no body `Lid (K:9)`"), "{command}: {e}");
    }
}

/// #32005: `with` measures other placements together with the one asked for: the bodies and
/// totals cover them all, and `placements` has a row for each with what its bodies add. A frame
/// 100 × 50 × 20 (100000 mm³), an arm 40 × 40 × 40 (64000 mm³) and, inside the arm, a pin
/// 10 × 10 × 80 (8000 mm³): the arm's row holds the pin; the frame and the arm together are
/// 172000 mm³. The arm given twice counts once; the pin with the arm it is inside is refused.
#[test]
fn occurrence_properties_measure_several_placements_together_with_a_row_for_each() {
    let mut s = Session::default();
    let placed = |s: &mut Session, name: &str, parent: Option<&str>, size: [f64; 3]| {
        let mut p = json!({"name": name, "grounded": false});
        if let Some(parent) = parent {
            p["parent"] = json!(parent);
        }
        let occurrence = run(s, "component.create", p)["occurrence"].as_u64().unwrap();
        run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name}));
        run(s, "component.activate", json!({"component": 0}));
        occurrence
    };
    let frame = placed(&mut s, "frame", None, [100.0, 50.0, 20.0]);
    let arm = placed(&mut s, "arm", None, [40.0, 40.0, 40.0]);
    let pin = placed(&mut s, "pin", Some("arm"), [10.0, 10.0, 80.0]);

    let alone = run(&mut s, "occurrence.properties", json!({"occurrence": frame}));
    assert!(alone.get("placements").is_none(), "{alone}");
    close(&alone["total"]["volume_mm3"], 100_000.0);

    let both = run(&mut s, "occurrence.properties", json!({"occurrence": frame, "with": [[arm], [arm], [frame]]}));
    close(&both["total"]["volume_mm3"], 172_000.0);
    assert_eq!(both["body_count"], 3, "{both}");
    assert!(both["total"]["center_of_mass"].is_array() && both["total"]["inertia_g_mm2"].is_array(), "{both}");
    let rows = both["placements"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 2, "{both}");
    assert_eq!((rows[0]["occurrence"].as_u64(), rows[0]["path"].clone(), rows[0]["body_count"].as_u64()), (Some(frame), json!([frame]), Some(1)));
    assert_eq!((rows[1]["occurrence"].as_u64(), rows[1]["path"].clone(), rows[1]["body_count"].as_u64()), (Some(arm), json!([arm]), Some(2)));
    assert!(
        rows[0]["name"].as_str().is_some_and(|n| n.starts_with("frame")) && rows[1]["name"].as_str().is_some_and(|n| n.starts_with("arm")),
        "{both}"
    );
    close(&rows[0]["volume_mm3"], 100_000.0);
    close(&rows[1]["volume_mm3"], 72_000.0);
    close(&rows[0]["area_mm2"], 2.0 * (100.0 * 50.0 + 100.0 * 20.0 + 50.0 * 20.0));
    let mass = |v: &Value| v["mass_g"].as_f64().unwrap_or(f64::NAN);
    assert!((mass(&rows[0]) + mass(&rows[1]) - mass(&both["total"])).abs() < 1e-6 * mass(&both["total"]), "{both}");
    assert!(mass(&rows[1]) > 0.0, "{both}");

    for (with, why) in [
        (json!([[arm, pin]]), "is inside another of the placements measured"),
        (json!([[arm], [arm, pin]]), "is inside another of the placements measured"),
        (json!([[frame, pin]]), "`with`:"),
        (json!("arm"), "`with` must be a list of placements"),
    ] {
        let p = json!({"occurrence": if with == json!([[arm, pin]]) { arm } else { frame }, "with": with});
        let e = s.execute("occurrence.properties", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
}

/// #12721: an occurrence's properties name where it sits, in its parent and in the world, as the
/// 3×4 matrix `occurrence.move` takes. A move that is still pending is included.
#[test]
fn occurrence_properties_report_the_placement_in_the_parent_and_in_the_world() {
    let mut s = Session::default();
    let arm = run(&mut s, "component.create", json!({"name": "arm", "grounded": false}))["occurrence"].as_u64().unwrap();
    let bracket = run(&mut s, "component.create", json!({"name": "bracket", "parent": "arm"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 8, "name": "Plate", "body_name": "bracket"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": arm, "matrix": [[1, 0, 0, 116], [0, 1, 0, 235], [0, 0, 1, 1492]]}));
    run(&mut s, "occurrence.move", json!({"occurrence": bracket, "matrix": [[0, 0, 1, 0], [0, 1, 0, -120], [-1, 0, 0, 0]]}));
    let r = run(&mut s, "occurrence.properties", json!({"occurrence": bracket, "path": [arm, bracket]}));
    let parent = &r["placement"]["in_parent"];
    let world = &r["placement"]["world"];
    close(&parent["position"][0], 0.0);
    close(&parent["position"][1], -120.0);
    close(&parent["position"][2], 0.0);
    close(&parent["axis"][1], 1.0);
    close(&parent["angle_deg"], 90.0);
    assert_eq!(parent["matrix"][0][2], 1.0);
    assert_eq!(parent["matrix"][1][3], -120.0);
    close(&world["position"][0], 116.0);
    close(&world["position"][1], 115.0);
    close(&world["position"][2], 1492.0);
    close(&world["angle_deg"], 90.0);
    let stored = s.doc.occurrences.iter().find(|o| o.id == arm).map(|o| o.transform[3][0]).expect("stored");
    run(&mut s, "occurrence.move", json!({"occurrence": arm, "translate": [4, 0, 0], "capture": false}));
    let pending = run(&mut s, "occurrence.properties", json!({"occurrence": bracket, "path": [arm, bracket]}));
    close(&pending["placement"]["world"]["position"][0], 120.0);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == arm).map(|o| o.transform[3][0]), Some(stored));
}

/// #12721: the matrix `occurrence.properties` reports goes back into `occurrence.move` as
/// `to_matrix`, in the same frame, and puts a second occurrence where the first one is. No turn
/// reads as 0° about +Z, and a half turn names its axis.
#[test]
fn a_reported_placement_goes_back_into_occurrence_move() {
    let mut s = Session::default();
    let arm = run(&mut s, "component.create", json!({"name": "arm", "grounded": false}))["occurrence"].as_u64().unwrap();
    let a = run(&mut s, "component.create", json!({"name": "a", "parent": "arm"}))["occurrence"].as_u64().unwrap();
    let b = run(&mut s, "component.create", json!({"name": "b", "parent": "arm"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    let still = run(&mut s, "occurrence.properties", json!({"occurrence": a, "path": [arm, a]}));
    close(&still["placement"]["in_parent"]["angle_deg"], 0.0);
    close(&still["placement"]["in_parent"]["axis"][2], 1.0);
    run(&mut s, "occurrence.move", json!({"occurrence": arm, "matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 30]]}));
    // A half turn about +X, then moved.
    run(&mut s, "occurrence.move", json!({"occurrence": a, "matrix": [[1, 0, 0, 5], [0, -1, 0, 6], [0, 0, -1, 7]]}));
    let read = run(&mut s, "occurrence.properties", json!({"occurrence": a, "path": [arm, a]}));
    let (local, world) = (&read["placement"]["in_parent"], &read["placement"]["world"]);
    close(&local["angle_deg"], 180.0);
    close(&local["axis"][0], 1.0);
    // The arm turns +X to +Y: (5, 6, 7) in it is (-6, 5, 7) from its origin.
    for (i, expected) in [4.0, 25.0, 37.0].into_iter().enumerate() {
        close(&world["position"][i], expected);
    }
    run(&mut s, "occurrence.move", json!({"occurrence": b, "to_matrix": local["matrix"], "space": "local"}));
    let copy = run(&mut s, "occurrence.properties", json!({"occurrence": b, "path": [arm, b]}));
    assert_eq!(copy["placement"]["in_parent"]["matrix"], local["matrix"]);
    for (row, expected) in copy["placement"]["world"]["matrix"].as_array().unwrap().iter().zip(world["matrix"].as_array().unwrap()) {
        for (x, y) in row.as_array().unwrap().iter().zip(expected.as_array().unwrap()) {
            close(x, y.as_f64().unwrap());
        }
    }
    run(&mut s, "occurrence.move", json!({"occurrence": b, "to_matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]], "space": "local"}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "to_matrix": world["matrix"], "space": "world"}));
    let back = run(&mut s, "occurrence.properties", json!({"occurrence": b, "path": [arm, b]}));
    for (row, expected) in back["placement"]["in_parent"]["matrix"].as_array().unwrap().iter().zip(local["matrix"].as_array().unwrap()) {
        for (x, y) in row.as_array().unwrap().iter().zip(expected.as_array().unwrap()) {
            close(x, y.as_f64().unwrap());
        }
    }
}

/// A closed B-rep body (its portable record decodes cleanly and it reports closed) that the
/// kernel cannot measure ("nonpositive mass or volume"), as an invalid imported solid would be.
fn unmeasurable_closed_body() -> solidcraft_kernel::Body {
    let body = crate::cmd::view_pick::tests::body_without_solidcore_form();
    assert!(!body.is_surface(), "body must still report as topologically closed");
    assert!(solidcraft_kernel::measure_mass(&body).is_err(), "measure_mass must reject this body");
    body
}

/// Adds the unmeasurable body to the model as one of the bodies of the last feature's component.
fn inject_unmeasurable(s: &mut Session, name: &str) {
    let last = s.model.results.last_mut().unwrap();
    let mut next = (*last.state).clone();
    let broken = solidcraft_doc::ModelBody::new(name.into(), unmeasurable_closed_body(), last.id);
    assert!(broken.is_closed(), "injected test body must report as closed");
    next.bodies.push(broken);
    last.state = std::sync::Arc::new(next);
}

#[test]
fn a_body_the_kernel_cannot_measure_is_skipped_with_a_warning_instead_of_failing_the_properties() {
    use crate::schema::component::{OccurrencePropertiesResult, PropertiesResult};
    use crate::schema::output_schema_for;
    use crate::schema::tests::conforms;

    let mut s = Session::default();
    let (_, occ_a, body_a) = box_in(&mut s, "Partner");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (comp_b, occ_b, body_b) = box_at(&mut s, "Valid", 30.0);
    inject_unmeasurable(&mut s, "BrokenBox");
    let (ra, rb) = (s.doc.density(&body_a), s.doc.density(&body_b));

    // The whole design: the totals cover the two valid cubes, the broken body is counted and named.
    let root = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(root["body_count"], 2, "{root}");
    assert_eq!(root["total"]["open_bodies_skipped"], 0, "{root}");
    assert_eq!(root["unmeasured_bodies"], json!(["BrokenBox"]), "{root}");
    close(&root["total"]["volume_mm3"], 2000.0);
    close(&root["total"]["mass_g"], ra + rb);
    close(&root["total"]["center_of_mass"][0], (5.0 * ra + 35.0 * rb) / (ra + rb));
    close(&root["total"]["bbox"]["max"][0], 40.0);
    assert!(root["total"]["inertia_g_mm2"].is_array(), "the valid bodies still give an inertia: {root}");
    let names: Vec<&str> = root["bodies"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str()).collect();
    assert_eq!(names, [body_a.as_str(), body_b.as_str()]);
    let warnings: Vec<&str> = root["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("`BrokenBox`") && warnings[0].contains("could not be measured") && warnings[0].contains("adds no mass"),
        "{warnings:?}"
    );

    // The component that holds it.
    let valid = run(&mut s, "component.properties", json!({"component": comp_b}));
    assert_eq!(valid["body_count"], 1, "{valid}");
    assert_eq!(valid["total"]["open_bodies_skipped"], 0, "{valid}");
    assert_eq!(valid["unmeasured_bodies"], json!(["BrokenBox"]), "{valid}");
    close(&valid["total"]["volume_mm3"], 1000.0);
    close(&valid["total"]["mass_g"], rb);
    assert_eq!(valid["warnings"].as_array().map(Vec::len), Some(1), "{valid}");

    // The occurrence that places it.
    let placed = run(&mut s, "occurrence.properties", json!({"occurrence": occ_b}));
    assert_eq!(placed["body_count"], 1, "{placed}");
    assert_eq!(placed["total"]["open_bodies_skipped"], 0, "{placed}");
    assert_eq!(placed["unmeasured_bodies"], json!(["BrokenBox"]), "{placed}");
    close(&placed["total"]["mass_g"], rb);
    close(&placed["total"]["center_of_mass"][0], 35.0);
    let placed_warnings: Vec<&str> = placed["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(placed_warnings.len() == 1 && placed_warnings[0].contains("`BrokenBox`"), "{placed_warnings:?}");

    // The other occurrence is as before: nothing skipped, no warnings.
    let other = run(&mut s, "occurrence.properties", json!({"occurrence": occ_a}));
    assert_eq!(other["total"]["open_bodies_skipped"], 0, "{other}");
    assert!(other.get("warnings").is_none() && other.get("unmeasured_bodies").is_none(), "{other}");

    // The replies keep matching their output schemas, the new `warnings` included.
    let schema = output_schema_for::<PropertiesResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &root), "{root} doesn't match {}", schema.as_value());
    let schema = output_schema_for::<OccurrencePropertiesResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &placed), "{placed} doesn't match {}", schema.as_value());
}

#[test]
fn replies_have_no_warnings_when_every_body_measures() {
    let mut s = Session::default();
    let (component, occurrence, _) = box_in(&mut s, "Block");
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    let by_component = run(&mut s, "component.properties", json!({"component": component}));
    assert_eq!(
        keys(&by_component),
        ["bodies", "body_count", "component", "coordinate_frame", "descendants", "name", "path", "placement_count", "total"]
    );
    assert_eq!(
        keys(&by_component["total"]),
        [
            "area_mm2",
            "bbox",
            "center_of_mass",
            "edges",
            "faces",
            "first_moment_g_mm",
            "inertia_g_mm2",
            "mass_g",
            "open_bodies_skipped",
            "principal_axes",
            "principal_moments_g_mm2",
            "vertices",
            "volume_mm3"
        ]
    );
    assert_eq!(by_component["total"]["open_bodies_skipped"], 0);
    let by_occurrence = run(&mut s, "occurrence.properties", json!({"occurrence": occurrence}));
    assert!(by_occurrence.get("warnings").is_none(), "{by_occurrence}");
    assert_eq!(by_occurrence["total"]["open_bodies_skipped"], 0);
}

/// A closed mesh body (a cube of 5e-5 mm) so small that its mesh encloses less than the 1e-12 mm³
/// an inertia is worked out from: it measures as a closed solid of tiny mass, but has no inertia.
fn tiny_mesh_body() -> solidcraft_kernel::Body {
    let e = 5e-5;
    let p = |x: f64, y: f64, z: f64| Vec3::new(x * e, y * e, z * e);
    let positions = [
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(0.0, 0.0, 1.0),
        p(1.0, 0.0, 1.0),
        p(1.0, 1.0, 1.0),
        p(0.0, 1.0, 1.0),
    ];
    let triangles: [[u32; 3]; 12] =
        [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    solidcraft_kernel::mesh_body(&positions, &triangles).unwrap()
}

#[test]
fn a_body_of_unknown_inertia_keeps_the_total_null_and_reports_the_partial_tensor_of_the_others() {
    use crate::schema::component::PropertiesResult;
    use crate::schema::output_schema_for;
    use crate::schema::tests::conforms;

    let mut s = Session::default();
    let (component, _, body) = box_in(&mut s, "Block");
    let last = s.model.results.last_mut().unwrap();
    let mut next = (*last.state).clone();
    let tiny = solidcraft_doc::ModelBody::new("TinyShell".into(), tiny_mesh_body(), last.id);
    assert!(tiny.is_closed(), "injected test body must report as closed");
    next.bodies.push(tiny);
    last.state = std::sync::Arc::new(next);
    let m = s.doc.density(&body);

    let r = run(&mut s, "component.properties", json!({"component": component, "about": [1, 2, 3]}));
    assert_eq!(r["total"]["open_bodies_skipped"], 0, "{r}");
    // The inertia and what comes from it stay null, as before.
    for key in ["inertia_g_mm2", "principal_moments_g_mm2", "principal_axes"] {
        assert_eq!(r["total"][key], Value::Null, "{key}");
    }
    assert_eq!(r["total"]["inertia_about"]["inertia_g_mm2"], Value::Null);
    // Nor is there a moment about an axis: the known bodies' alone would read as the whole's (#10998).
    let axis = run(&mut s, "component.properties", json!({"component": component, "about": {"axis": "X"}}));
    assert_eq!(axis["total"]["inertia_omitted_bodies"], json!(["TinyShell"]), "{axis}");
    for key in ["moment_g_mm2", "radius_of_gyration_mm"] {
        assert_eq!(axis["total"]["inertia_about"][key], Value::Null, "{key}");
    }
    // The cube's own tensor, about the centre of mass of all the closed bodies (the tiny one weighs nothing).
    assert_eq!(r["total"]["inertia_omitted_bodies"], json!(["TinyShell"]), "{r}");
    let each = m * 200.0 / 12.0;
    tensor_close(&r["total"]["partial_inertia_g_mm2"], [[each, 0.0, 0.0], [0.0, each, 0.0], [0.0, 0.0, each]], 1e-9);
    let schema = output_schema_for::<PropertiesResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r} doesn't match {}", schema.as_value());
}

/// A part of its own holding a 40 × 20 × 10 mm block, one corner at the origin: 10.32 g of the
/// default material. Its occurrence.
fn inertia_block(s: &mut Session) -> u64 {
    let c = run(s, "component.create", json!({"name": "Block", "grounded": false}));
    run(s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    run(s, "component.activate", json!({"component": "root"}));
    c["occurrence"].as_u64().unwrap()
}

/// The design's moment about `axis` and its radius of gyration.
fn about_axis(s: &mut Session, axis: Value) -> (f64, f64) {
    let r = run(s, "component.properties", json!({"component": "root", "about": {"axis": axis}}));
    let about = &r["total"]["inertia_about"];
    (about["moment_g_mm2"].as_f64().unwrap(), about["radius_of_gyration_mm"].as_f64().unwrap())
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-9 * want.abs().max(1.0), "{got} != {want}");
}

/// #10998: a 40 × 20 × 10 mm block of 10.32 g about its bottom edge along X (m (20² + 10²) / 3 =
/// 1720 g·mm²), about the diagonal of its bottom face (894.4) and about a corner. The values about
/// the centre of mass stay what they were.
#[test]
fn a_blocks_moments_about_its_edge_its_diagonal_and_its_corner_match_the_closed_forms() {
    let mut s = Session::default();
    inertia_block(&mut s);
    let r = run(&mut s, "component.properties", json!({"component": "root", "about": {"axis": {"edge": [20, 0, 0]}}}));
    let total = &r["total"];
    close(&total["mass_g"], 10.32);
    tensor_close(&total["inertia_g_mm2"], [[430.0, 0.0, 0.0], [0.0, 1462.0, 0.0], [0.0, 0.0, 1720.0]], 1e-9);
    let about = &total["inertia_about"];
    near(about["moment_g_mm2"].as_f64().unwrap(), 1720.0);
    near(about["radius_of_gyration_mm"].as_f64().unwrap(), (500.0f64 / 3.0).sqrt());
    assert_eq!(about["axis"]["direction"], json!([1.0, 0.0, 0.0]), "{about}");
    assert_eq!((&about["axis"]["origin"][1], &about["axis"]["origin"][2]), (&json!(0.0), &json!(0.0)), "{about}");
    assert!(about.get("point").is_none() && about.get("inertia_g_mm2").is_none(), "{about}");

    // The same line by other names, and the line through the centre of mass along Z.
    for axis in [json!("X"), json!({"dir": [3, 0, 0]}), json!({"origin": ["2 cm", 0, 0], "dir": [-1, 0, 0]})] {
        near(about_axis(&mut s, axis).0, 1720.0);
    }
    near(about_axis(&mut s, json!({"origin": [20, 10, -7], "dir": [0, 0, 1]})).0, 1720.0);
    near(about_axis(&mut s, json!({"origin": [20, 10, -7], "dir": [1, 0, 0]})).0, 430.0 + 10.32 * 144.0);

    // The diagonal, either way along it.
    let (moment, radius) = about_axis(&mut s, json!({"dir": [40, 20, 0]}));
    near(moment, 894.4);
    near(radius, (894.4f64 / 10.32).sqrt());
    assert_eq!(about_axis(&mut s, json!({"dir": [-40, -20, 0]})), (moment, radius));

    // A corner gives the whole tensor, as the same point given in mm does.
    let point = run(&mut s, "component.properties", json!({"component": "root", "about": [40, 20, 10]}));
    let diagonal = |a: f64, b: f64| 10.32 * (a * a + b * b) / 3.0;
    let product = |a: f64, b: f64| -10.32 * a * b / 4.0;
    let want = [
        [diagonal(20.0, 10.0), product(40.0, 20.0), product(40.0, 10.0)],
        [product(40.0, 20.0), diagonal(40.0, 10.0), product(20.0, 10.0)],
        [product(40.0, 10.0), product(20.0, 10.0), diagonal(40.0, 20.0)],
    ];
    tensor_close(&point["total"]["inertia_about"]["inertia_g_mm2"], want, 1e-9);
    for about in [json!({"point": {"vertex": [40, 20, 10]}}), json!({"point": [40, 20, 10]}), json!({"point": {"point": [40, 20, 10]}})] {
        let picked = run(&mut s, "component.properties", json!({"component": "root", "about": about}));
        assert_eq!(picked["total"]["inertia_about"], point["total"]["inertia_about"], "{about}");
    }
}

/// #10998: a round face or a circular edge gives its axis; a construction axis or point and a
/// component's origin give theirs, by name or as a design saves them, and none when suppressed.
#[test]
fn inertia_about_a_round_face_and_construction_geometry() {
    let mut s = Session::default();
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": pin["occurrence"], "translate": [30, 0, 0]}));
    let r = run(&mut s, "component.properties", json!({"component": "root"}));
    let m = r["total"]["mass_g"].as_f64().unwrap();
    let origin = format!("o:{}/origin/Z", pin["occurrence"]);
    for axis in [json!({"face": [38, 0, 5]}), json!({"edge": [30, 8, 10]}), json!(origin), json!({"type": "datum", "datum": origin})] {
        let (moment, radius) = about_axis(&mut s, axis);
        near(moment, m * 32.0);
        near(radius, 32.0f64.sqrt());
    }

    let axis = run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 5]}, "name": "Hinge"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [30, 0, 5]}, "name": "Middle"}));
    near(about_axis(&mut s, json!("Hinge")).0, m * (32.0 + 900.0));
    near(about_axis(&mut s, json!({"type": "axis", "feature": axis["feature"]})).0, m * (32.0 + 900.0));
    for about in [json!({"point": "Middle"}), json!({"point": {"construct_point": "Middle"}}), json!({"point": {"type": "point", "p": [30, 0, 5]}})] {
        let r = run(&mut s, "component.properties", json!({"component": "root", "about": about}));
        assert_eq!(r["total"]["inertia_about"]["point"], json!([30.0, 0.0, 5.0]), "{about}");
        let (got, own) = (tensor(&r["total"]["inertia_about"]["inertia_g_mm2"]), tensor(&r["total"]["inertia_g_mm2"]));
        near(got[2][2], own[2][2]);
    }
    // A line drawn in a sketch, along Y through X = 30.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
    run(&mut s, "sketch.line", json!({"points": [[30, -20], [30, 20]], "ids": ["shaft"]}));
    run(&mut s, "sketch.finish", json!({}));
    near(about_axis(&mut s, json!({"sketch": "Layout", "curve": "shaft"})).0, m * ((3.0 * 64.0 + 100.0) / 12.0 + 25.0));
    run(&mut s, "timeline.suppress", json!({"features": ["Hinge"], "suppressed": true}));
    let error = s.execute("component.properties", &json!({"component": "root", "about": {"axis": "Hinge"}})).unwrap_err().to_string();
    assert!(error.contains("`Hinge` is not in the model now"), "{error}");
}

/// #10998: the moment about a part's own edge stays when the part is moved or turned, captured or
/// not. An exploded view moves nothing: picks and values stay where the design has the part.
#[test]
fn a_moved_and_turned_part_keeps_its_moment_about_its_own_edge() {
    let mut s = Session::default();
    let block = inertia_block(&mut s);
    // A second part for the exploded view, which needs two placements.
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let edge = |s: &mut Session, at: [f64; 3]| {
        let r = run(s, "occurrence.properties", json!({"occurrence": block, "about": {"axis": {"edge": at}}}));
        near(r["total"]["inertia_about"]["moment_g_mm2"].as_f64().unwrap(), 1720.0);
        near(r["total"]["inertia_about"]["radius_of_gyration_mm"].as_f64().unwrap(), (500.0f64 / 3.0).sqrt());
        r["total"]["inertia_about"]["axis"]["direction"].clone()
    };
    run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [300, -70, 25], "capture": false}));
    assert_eq!(edge(&mut s, [320.0, -70.0, 25.0]), json!([1.0, 0.0, 0.0]));
    // A view is shown once the moves are captured.
    run(&mut s, "component.capture_position", json!({}));
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": block, "translate": [0, 0, 60]}]}))["view"].clone();
    run(&mut s, "explode.show", json!({"view": view}));
    assert_eq!(edge(&mut s, [320.0, -70.0, 25.0]), json!([1.0, 0.0, 0.0]));
    run(&mut s, "explode.show", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [-300, 70, -25]}));
    // A quarter turn about Z puts the edge along Y.
    run(&mut s, "occurrence.move", json!({"occurrence": block, "axis": [0, 0, 1], "angle": "90 deg"}));
    let along = edge(&mut s, [0.0, 20.0, 0.0]);
    assert!((along[1].as_f64().unwrap() - 1.0).abs() < 1e-12, "{along}");
}

/// #10998: two pins half a millimetre apart. A point on one's round face gives that one's axis,
/// whichever comes first in the design, and a point in the gap gives none.
#[test]
fn a_round_face_beside_another_gives_its_own_axis() {
    let mut s = Session::default();
    for (name, x) in [("Left", 0.0), ("Right", 10.5)] {
        run(&mut s, "solid.cylinder", json!({"base": [x, 0, 0], "radius": 5, "height": 20, "operation": "new", "body_name": name}));
    }
    for (at, x) in [(5.0, 0.0), (5.5, 10.5)] {
        let r = run(&mut s, "component.properties", json!({"component": "root", "about": {"axis": {"face": [at, 0, 10]}}}));
        let origin = &r["total"]["inertia_about"]["axis"]["origin"];
        assert!((origin[0].as_f64().unwrap() - x).abs() < 1e-9, "face at x = {at}: {origin}");
    }
    let error = s.execute("component.properties", &json!({"component": "root", "about": {"axis": {"face": [5.25, 0, 10]}}})).unwrap_err().to_string();
    assert!(error.contains("`about`: no face at [5.25, 0, 10]"), "{error}");
}

/// #10998: a part placed twice has every edge and vertex twice. A pick is the one of the placement
/// it lies on, for a vertex saved by its edges' names too. Where an edge of each passes through the
/// point, `body` says which one was picked.
#[test]
fn an_edge_picked_on_the_second_placement_is_that_placements() {
    let mut s = Session::default();
    let first = inertia_block(&mut s);
    let component = s.doc.occurrences.iter().find(|o| o.id == first).unwrap().component;
    let copy = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [100, 0, 0]}));
    let second = copy["occurrence"].clone();
    let about = |s: &mut Session, occurrence: Value, axis: Value| {
        run(s, "occurrence.properties", json!({"occurrence": occurrence, "about": {"axis": axis}}))["total"]["inertia_about"].clone()
    };
    // The second one's edge along Y at x = 100: its own part about it, and the first part, whose
    // centre is 80 mm from it along X.
    let edge = json!({"edge": [100, 10, 0]});
    let own = 10.32 * (40.0 * 40.0 + 10.0 * 10.0) / 3.0;
    let got = about(&mut s, second.clone(), edge.clone());
    near(got["moment_g_mm2"].as_f64().unwrap(), own);
    assert!((got["axis"]["origin"][0].as_f64().unwrap() - 100.0).abs() < 1e-9, "{got}");
    near(about(&mut s, json!(first), edge)["moment_g_mm2"].as_f64().unwrap(), 1462.0 + 10.32 * (80.0 * 80.0 + 25.0));
    // The corner at the origin and the same one of the second, saved by the same edge names.
    let mut corner = solidcraft_doc::construct::GeoRef::Vertex { at: Vec3::ZERO, edges: None };
    corner.name_picks(&s.world_state().unwrap());
    for x in [0.0, 100.0] {
        if let solidcraft_doc::construct::GeoRef::Vertex { at, edges } = &mut corner {
            assert!(edges.is_some());
            *at = Vec3::new(x, 0.0, 0.0);
        }
        let point = serde_json::to_value(&corner).unwrap();
        let r = run(&mut s, "occurrence.properties", json!({"occurrence": first, "about": {"point": point}}));
        assert_eq!(r["total"]["inertia_about"]["point"], json!([x, 0.0, 0.0]), "{corner:?}");
    }

    // Turned and put under the first, so its edge along Y crosses the first one's edge along X.
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [-100, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": second, "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [20, -10, -10]}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    for (body, along) in bodies.iter().zip([0, 1]) {
        let got = about(&mut s, json!(first), json!({"edge": [20, 0, 0], "body": body}));
        assert!((got["axis"]["direction"][along].as_f64().unwrap() - 1.0).abs() < 1e-12, "{body}: {got}");
    }
    // The same corner of each part, on the part named.
    for (body, vertex, found) in [(&bodies[0], [0, 0, 0], true), (&bodies[1], [0, 0, 0], false), (&bodies[1], [20, -10, 0], true)] {
        let params = json!({"occurrence": first, "about": {"point": {"vertex": vertex, "body": body}}});
        assert_eq!(s.execute("occurrence.properties", &params).is_ok(), found, "{body} {vertex:?}");
    }
}

/// #10998: a line of a part's sketch is taken at the placement that is active, where the sketch is
/// drawn: 100 mm along X for the second one. An exploded view that lifts it doesn't change that.
#[test]
fn a_sketch_line_of_the_active_placement_stays_there_in_an_exploded_view() {
    let mut s = Session::default();
    let arm = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]], "ids": ["hinge"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": arm["component"], "translate": [100, 0, 0]}))["occurrence"].clone();
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": copy, "translate": [0, 0, 60]}]}))["view"].clone();
    run(&mut s, "component.activate", json!({"component": arm["component"], "occurrence": copy, "path": [copy]}));
    for shown in [json!({}), json!({"view": view})] {
        run(&mut s, "explode.show", shown.clone());
        let about = json!({"axis": {"sketch": "Layout", "curve": "hinge"}});
        let r = run(&mut s, "occurrence.properties", json!({"occurrence": copy, "about": about}))["total"]["inertia_about"].clone();
        let at = |k: usize| r["axis"]["origin"][k].as_f64().unwrap();
        assert!((at(0) - 100.0).abs() < 1e-9 && at(2).abs() < 1e-9, "{shown}: {r}");
        near(r["moment_g_mm2"].as_f64().unwrap(), 10.32 * (40.0 * 40.0 + 10.0 * 10.0) / 3.0);
    }
}

/// #10998: a saved edge, face or vertex of a part placed twice is that of the placement its point
/// lies on, however near the other one is and however far from the origin they are.
#[test]
fn a_saved_pick_is_the_exact_one_of_two_placements_that_nearly_touch() {
    let mut s = Session::default();
    let saved = |s: &Session, mut pick: solidcraft_doc::construct::GeoRef| {
        pick.name_picks(&s.world_state().unwrap());
        serde_json::to_value(&pick).unwrap()
    };
    let at = |pick: &Value, p: [f64; 3]| {
        let mut pick = pick.clone();
        pick["at"] = serde_json::to_value(Vec3::from(p)).unwrap();
        pick.as_object_mut().unwrap().remove("body");
        pick
    };
    // The second block turned a quarter and 0.02 mm higher: its edge that ran along X runs along Y.
    let block = inertia_block(&mut s);
    let component = s.doc.occurrences.iter().find(|o| o.id == block).unwrap().component;
    let edge = saved(&s, solidcraft_doc::construct::GeoRef::Edge { at: Vec3::new(20.0, 0.0, 0.0), name: None });
    assert!(edge["name"].is_string(), "{edge}");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 0.02]}))["occurrence"].clone();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "axis": [0, 0, 1], "angle": "90 deg"}));
    for (occurrence, p, along) in [(json!(block), [0.01, 0.0, 0.0], 0), (second, [0.0, 0.01, 0.02], 1)] {
        let params = json!({"occurrence": occurrence, "about": {"axis": at(&edge, p)}});
        let about = run(&mut s, "occurrence.properties", params)["total"]["inertia_about"].clone();
        assert!((about["axis"]["direction"][along].as_f64().unwrap() - 1.0).abs() < 1e-12, "{p:?}: {about}");
        near(about["moment_g_mm2"].as_f64().unwrap(), 1720.0);
    }

    // Two pins 0.005 mm apart.
    let mut s = Session::default();
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let wall = saved(&s, solidcraft_doc::construct::GeoRef::Face { at: Vec3::new(5.0, 0.0, 10.0), name: None, body: None });
    assert!(wall["name"].is_string(), "{wall}");
    run(&mut s, "occurrence.copy", json!({"component": pin["component"], "translate": [10.005, 0, 0]}));
    for (p, x) in [(5.0, 0.0), (5.005, 10.005)] {
        let params = json!({"component": "root", "about": {"axis": at(&wall, [p, 0.0, 10.0])}});
        let about = run(&mut s, "component.properties", params)["total"]["inertia_about"].clone();
        assert!((about["axis"]["origin"][0].as_f64().unwrap() - x).abs() < 1e-9, "{p}: {about}");
    }

    // A corner of a 1 mm cube, here and a kilometre out.
    let mut s = Session::default();
    let cube = run(&mut s, "component.create", json!({"name": "Cube", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let corner = saved(&s, solidcraft_doc::construct::GeoRef::Vertex { at: Vec3::new(1.0, 0.0, 0.0), edges: None });
    assert!(corner["edges"].is_array(), "{corner}");
    for out in [0.0, 1e6] {
        if out > 0.0 {
            run(&mut s, "occurrence.move", json!({"occurrence": cube["occurrence"], "translate": [out, 0, 0]}));
        }
        let params = json!({"occurrence": cube["occurrence"], "about": {"point": at(&corner, [out + 1.0, 0.0, 0.0])}});
        let point = run(&mut s, "occurrence.properties", params)["total"]["inertia_about"]["point"].clone();
        for (k, want) in [out + 1.0, 0.0, 0.0].into_iter().enumerate() {
            assert!((point[k].as_f64().unwrap() - want).abs() < 1e-6, "{out}: {point}");
        }
    }
}

/// #10998: a saved round face is still found where the body it was saved on has another name now, or
/// was joined to another body.
#[test]
fn a_saved_face_is_found_on_the_body_that_has_it_now() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    let mut wall = solidcraft_doc::construct::GeoRef::Face { at: Vec3::new(5.0, 0.0, 10.0), name: None, body: None };
    wall.name_picks(&s.world_state().unwrap());
    let mut wall = serde_json::to_value(&wall).unwrap();
    assert!(wall["name"].is_string(), "{wall}");
    wall["body"] = json!("Pin");
    let found = |s: &mut Session, when: &str| {
        let about = run(s, "component.properties", json!({"component": "root", "about": {"axis": wall}}))["total"]["inertia_about"].clone();
        let axis = &about["axis"];
        assert!(axis["origin"][0].as_f64().unwrap().abs() < 1e-9 && axis["origin"][1].as_f64().unwrap().abs() < 1e-9, "{when}: {about}");
        assert!((axis["direction"][2].as_f64().unwrap() - 1.0).abs() < 1e-12, "{when}: {about}");
    };
    found(&mut s, "as it was saved");
    run(&mut s, "body.rename", json!({"body": "Pin", "name": "Dowel"}));
    found(&mut s, "renamed");
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, -10], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Dowel"], "operation": "join"}));
    assert!(s.world_state().unwrap().body("Dowel").is_none());
    found(&mut s, "joined to the plate");
}

/// #10998: a saved edge, vertex or round face of a placement that was deleted is not read as that of
/// another placement of the part.
#[test]
fn a_saved_pick_of_a_deleted_placement_is_refused() {
    use solidcraft_doc::construct::GeoRef;
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 50, 0], "radius": 5, "height": 20, "operation": "new", "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let saved = |mut pick: GeoRef, at: [f64; 3], body: Option<&str>| {
        pick.name_picks(&world);
        let mut pick = serde_json::to_value(&pick).unwrap();
        assert!(pick["name"].is_string() || pick["edges"].is_array(), "{pick}");
        pick["at"] = serde_json::to_value(Vec3::from(at)).unwrap();
        if let Some(body) = body {
            pick["body"] = json!(body);
        }
        pick
    };
    // Each on the placement 100 mm along X, the one that is deleted.
    let edge = saved(GeoRef::Edge { at: Vec3::new(0.0, 10.0, 0.0), name: None }, [100.0, 10.0, 0.0], None);
    let corner = saved(GeoRef::Vertex { at: Vec3::ZERO, edges: None }, [100.0, 0.0, 0.0], None);
    let wall = |body| saved(GeoRef::Face { at: Vec3::new(25.0, 50.0, 10.0), name: None, body: None }, [125.0, 50.0, 10.0], body);
    let copy =
        |s: &mut Session, x: f64| run(s, "occurrence.copy", json!({"component": part["component"], "translate": [x, 0, 0]}))["occurrence"].clone();
    let second = copy(&mut s, 100.0);
    let third = copy(&mut s, 300.0);
    let about = |pick: &Value| json!({"component": "root", "about": pick});
    let picks = [
        (json!({"axis": edge}), "edge", 100.0),
        (json!({"point": corner}), "vertex", 100.0),
        (json!({"axis": wall(None)}), "face", 120.0),
        (json!({"axis": wall(Some("Pin (Part:2)"))}), "face", 120.0),
    ];
    for (pick, what, x) in &picks {
        let found = run(&mut s, "component.properties", about(pick))["total"]["inertia_about"].clone();
        close(if *what == "vertex" { &found["point"][0] } else { &found["axis"]["origin"][0] }, *x);
    }
    run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    for (pick, what, _) in &picks {
        let error = s.execute("component.properties", &about(pick)).unwrap_err().to_string();
        assert!(error.contains(&format!("the {what} picked is no longer there")), "{pick}: {error}");
    }
    // With one placement left the body it was saved on still tells that the face is another one.
    run(&mut s, "selection.delete", json!({"occurrences": [third]}));
    let error = s.execute("component.properties", &about(&picks[3].0)).unwrap_err().to_string();
    assert!(error.contains("the face picked is no longer there"), "{error}");
}

/// #10998: a body of a part's first placement has the part's own name for it (`Pin`), which the next
/// placement gets when the first one, or the assembly holding it, is deleted. A pick saved on the first
/// is refused then, not read as the next one's. A placement that was only moved keeps its picks.
#[test]
fn a_saved_pick_is_not_the_next_placements_that_got_its_bodys_name() {
    use solidcraft_doc::construct::GeoRef;
    // Where along X what the pick names is: the edge runs along Y, the pin along Z.
    let found = |s: &mut Session, pick: &Value| -> Result<f64, String> {
        let r = s.execute("component.properties", &json!({"component": "root", "about": pick})).map_err(|e| e.to_string())?;
        let about = &r["total"]["inertia_about"];
        Ok(if pick["point"].is_null() { &about["axis"]["origin"][0] } else { &about["point"][0] }.as_f64().unwrap())
    };
    let gone = |s: &mut Session, picks: &[(Value, &str, f64)], when: &str| {
        for (pick, what, _) in picks {
            let got = found(s, pick);
            assert!(got.as_ref().is_err_and(|e| e.contains(&format!("the {what} picked is no longer there"))), "{when}, {pick}: {got:?}");
        }
    };
    let shift = |s: &mut Session, occurrence: &Value, x: f64, capture: bool| {
        run(s, "occurrence.move", json!({"occurrence": occurrence, "translate": [x, 0, 0], "capture": capture}));
    };
    let saved = |s: &Session, mut pick: GeoRef| {
        pick.name_picks(&s.world_state().unwrap());
        serde_json::to_value(&pick).unwrap()
    };
    for assembly in [false, true] {
        let mut s = Session::default();
        // The assembly, or the part itself, is what is placed three times.
        let mut placed = json!(null);
        for name in ["Assembly", "Part"].into_iter().skip(usize::from(!assembly)) {
            let made = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
            placed = if placed.is_null() { made } else { placed };
        }
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"base": [20, 50, 0], "radius": 5, "height": 20, "operation": "new", "body_name": "Pin"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let first = placed["occurrence"].clone();
        let wall = GeoRef::Face { at: Vec3::new(25.0, 50.0, 10.0), name: None, body: None };
        let mut picks = vec![
            (json!({"axis": saved(&s, GeoRef::Edge { at: Vec3::new(0.0, 10.0, 0.0), name: None })}), "edge", 0.0),
            (json!({"point": saved(&s, GeoRef::Vertex { at: Vec3::ZERO, edges: None })}), "vertex", 0.0),
            (json!({"axis": saved(&s, wall.clone())}), "face", 20.0),
        ];
        for capture in [false, true] {
            shift(&mut s, &first, 70.0, capture);
            for (pick, _, x) in &picks {
                let got = found(&mut s, pick);
                assert!(got.as_ref().is_ok_and(|got| (got - x - 70.0).abs() < 1e-9), "the only one moved, {pick}: {got:?}");
            }
            shift(&mut s, &first, -70.0, capture);
        }

        let copy = |s: &mut Session, x: f64| {
            run(s, "occurrence.copy", json!({"component": placed["component"], "translate": [x, 0, 0]}))["occurrence"].clone()
        };
        let (second, third) = (copy(&mut s, 100.0), copy(&mut s, 300.0));
        // Several bodies have the wall now, so the pick keeps the one it was made on.
        let on_pin = json!({"axis": saved(&s, wall)});
        assert_eq!(on_pin["axis"]["body"], "Pin", "{on_pin}");
        for capture in [false, true] {
            shift(&mut s, &first, 70.0, capture);
            let got = found(&mut s, &on_pin);
            assert!(got.as_ref().is_ok_and(|got| (got - 90.0).abs() < 1e-9), "the first of three moved: {got:?}");
            shift(&mut s, &first, -70.0, capture);
        }
        picks.push((on_pin.clone(), "face", 20.0));

        run(&mut s, "selection.delete", json!({"occurrences": [first]}));
        assert!(s.world_state().unwrap().body("Pin").is_some(), "the next placement has the name");
        gone(&mut s, &picks, "the first of three deleted");
        run(&mut s, "selection.delete", json!({"occurrences": [second]}));
        gone(&mut s, &picks, "one left");

        // On the one left, which has the name now, a pick is found where its point is. Once that one is
        // moved, nothing saved tells which placement had the name when the pick was made.
        let mut on_third = on_pin;
        on_third["axis"]["at"] = serde_json::to_value(Vec3::new(325.0, 50.0, 10.0)).unwrap();
        close(&json!(found(&mut s, &on_third).unwrap()), 320.0);
        shift(&mut s, &third, 70.0, true);
        gone(&mut s, &[(on_third, "face", 320.0)], "the one left moved");
    }
}

/// A block `Block` 40 mm long (`long`) with a corner at the origin and beside it a pin `Pin` of 5 mm radius
/// (`wall`) about the vertical line at x = 20, in the last of `components`, each made in the one before.
/// The reply for the first of them.
fn block_and_pin(s: &mut Session, components: &[&str]) -> Value {
    for (name, size) in [("long", "40 mm"), ("wall", "5 mm")] {
        run(s, "parameters.add", json!({"name": name, "expression": size}));
    }
    let made: Vec<Value> = components.iter().map(|name| run(s, "component.create", json!({"name": name, "grounded": false}))).collect();
    run(s, "solid.box", json!({"length": "long", "width": 20, "height": 10, "body_name": "Block"}));
    run(s, "solid.cylinder", json!({"base": [20, 50, 0], "radius": "wall", "height": 20, "operation": "new", "body_name": "Pin"}));
    run(s, "component.activate", json!({"component": "root"}));
    made[0].clone()
}

/// An edge and a vertex of [`block_and_pin`]'s right end and the pin's wall, as saved on the placement
/// `x` mm along X, whose bodies' names have `label` after the part's own.
fn saved_on_placement(s: &Session, x: f64, label: &str) -> [(&'static str, Value); 3] {
    use solidcraft_doc::construct::GeoRef;
    let world = s.world_state().unwrap();
    let saved = |mut pick: GeoRef, at: [f64; 3], body: &str| {
        pick.name_picks(&world);
        let mut pick = serde_json::to_value(&pick).unwrap();
        assert!(pick["name"].is_string() || pick["edges"].is_array(), "{pick}");
        pick["at"] = json!([x + at[0], at[1], at[2]]);
        pick["body"] = json!(format!("{body}{label}"));
        pick
    };
    let edge = saved(GeoRef::Edge { at: Vec3::new(40.0, 10.0, 0.0), name: None }, [40.0, 10.0, 0.0], "Block");
    let corner = saved(GeoRef::Vertex { at: Vec3::new(40.0, 0.0, 0.0), edges: None }, [40.0, 0.0, 0.0], "Block");
    let wall = saved(GeoRef::Face { at: Vec3::new(25.0, 50.0, 10.0), name: None, body: None }, [25.0, 50.0, 10.0], "Pin");
    [("edge", json!({"axis": edge})), ("vertex", json!({"point": corner})), ("face", json!({"axis": wall}))]
}

/// Where along X what `pick` names is: an edge along Y, a vertex or a pin's axis.
fn picked_x(s: &mut Session, pick: &Value) -> Result<f64, String> {
    let r = s.execute("component.properties", &json!({"component": "root", "about": pick})).map_err(|e| e.to_string())?;
    let about = &r["total"]["inertia_about"];
    Ok(if pick["point"].is_null() { &about["axis"]["origin"][0] } else { &about["point"][0] }.as_f64().unwrap())
}

/// [`saved_on_placement`]'s picks are found: the block's right end at x = `end`, the pin's axis at `axis`.
fn found_at(s: &mut Session, picks: &[(&str, Value)], end: f64, axis: f64, when: &str) {
    for (what, pick) in picks {
        let got = picked_x(s, pick);
        let want = if *what == "face" { axis } else { end };
        assert!(got.as_ref().is_ok_and(|got| (got - want).abs() < 1e-9), "{when}, {what}: {got:?}, not {want}");
    }
}

fn refused_as_gone(s: &mut Session, picks: &[(&str, Value)], when: &str) {
    for (what, pick) in picks {
        let got = picked_x(s, pick);
        assert!(got.as_ref().is_err_and(|e| e.contains("picked is no longer there")), "{when}, {what}: {got:?}");
    }
}

fn resize_block_and_pin(s: &mut Session, long: &str, wall: &str) {
    run(s, "parameters.change", json!({"name": "long", "expression": long}));
    run(s, "parameters.change", json!({"name": "wall", "expression": wall}));
}

/// #10998: the number in `Pin (Part:2)` is free again once that placement is deleted, and the next copy of
/// the part, or of the assembly holding it, gets it. A pick saved on the deleted one is refused then, not
/// read on the copy. A pick on a placement that is still there follows a change of the part's size, also
/// after a later placement was deleted.
#[test]
fn a_saved_pick_is_not_the_copys_that_got_its_placements_number() {
    for (components, label) in [(&["Part"][..], " (Part:2)"), (&["Assembly", "Part"][..], " (Assembly:2/Part:1)")] {
        let mut s = Session::default();
        let placed = block_and_pin(&mut s, components)["component"].clone();
        let copy = |s: &mut Session, x: f64| run(s, "occurrence.copy", json!({"component": placed, "translate": [x, 0, 0]}))["occurrence"].clone();
        let picks = saved_on_placement(&s, 100.0, label);
        let second = copy(&mut s, 100.0);
        found_at(&mut s, &picks, 140.0, 120.0, "as they were saved");
        let third = copy(&mut s, 200.0);
        run(&mut s, "selection.delete", json!({"occurrences": [third]}));
        resize_block_and_pin(&mut s, "60 mm", "8 mm");
        found_at(&mut s, &picks, 160.0, 120.0, "20 mm longer");
        resize_block_and_pin(&mut s, "40 mm", "5 mm");

        run(&mut s, "selection.delete", json!({"occurrences": [second]}));
        copy(&mut s, 300.0);
        let world = s.world_state().unwrap();
        assert!(["Block", "Pin"].iter().all(|body| world.body(&format!("{body}{label}")).is_some()), "the copy has the number");
        refused_as_gone(&mut s, &picks, "its placement deleted and the part copied again");
    }
}

/// #10998: a sketch line and a construction axis of a part placed twice are those of the placement
/// measured, whichever one is active. For the whole design they are where the view draws them.
#[test]
fn a_parts_own_sketch_line_and_axis_are_those_of_the_placement_measured() {
    let mut s = Session::default();
    let arm = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]], "ids": ["hinge"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 5, 0]}, "name": "Pivot"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (component, first) = (arm["component"].clone(), arm["occurrence"].clone());
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [100, 0, 0]}))["occurrence"].clone();
    let axes = [json!({"sketch": "Layout", "curve": "hinge"}), json!("Pivot")];
    for active in [None, Some(&first), Some(&second)] {
        let activate = match active {
            Some(o) => json!({"component": component, "occurrence": o, "path": [o]}),
            None => json!({"component": "root"}),
        };
        run(&mut s, "component.activate", activate);
        for ((occurrence, x), axis) in [(&first, 0.0), (&second, 100.0)].into_iter().flat_map(|m| axes.iter().map(move |a| (m, a))) {
            let r = run(&mut s, "occurrence.properties", json!({"occurrence": occurrence, "about": {"axis": axis}}));
            let about = &r["total"]["inertia_about"];
            assert!((about["axis"]["origin"][0].as_f64().unwrap() - x).abs() < 1e-9, "{active:?} {axis}: {about}");
            near(about["moment_g_mm2"].as_f64().unwrap(), 10.32 * (40.0 * 40.0 + 10.0 * 10.0) / 3.0);
        }
        let whole = run(&mut s, "component.properties", json!({"component": "root", "about": {"axis": axes[0]}}));
        let drawn = if active == Some(&second) { 100.0 } else { 0.0 };
        close(&whole["total"]["inertia_about"]["axis"]["origin"][0], drawn);
    }
}

/// #10998: a 3D sketch line kept in the design's coordinates, as older designs have them, stays there
/// whichever placement of its part is measured or active: 20 mm from the middle of the first block,
/// 120 mm from the second's.
#[test]
fn a_sketch_line_kept_in_the_designs_coordinates_belongs_to_no_placement() {
    let mut s = Session::default();
    let arm = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let sketch = s.active_sketch.unwrap();
    let line = s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::ZERO, Vec3::new(0.0, 20.0, 0.0)]).unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (component, first) = (arm["component"].clone(), arm["occurrence"].clone());
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [100, 0, 0]}))["occurrence"].clone();
    for active in [None, Some(&first), Some(&second)] {
        let activate = match active {
            Some(o) => json!({"component": component, "occurrence": o, "path": [o]}),
            None => json!({"component": "root"}),
        };
        run(&mut s, "component.activate", activate);
        for (occurrence, middle) in [(&first, 20.0), (&second, 120.0)] {
            let axis = json!({"sketch": "Layout", "curve": line});
            let r = run(&mut s, "occurrence.properties", json!({"occurrence": occurrence, "about": {"axis": axis}}));
            let about = &r["total"]["inertia_about"];
            assert!(about["axis"]["origin"][0].as_f64().unwrap().abs() < 1e-9, "{active:?} {occurrence}: {about}");
            near(about["moment_g_mm2"].as_f64().unwrap(), 10.32 * ((40.0 * 40.0 + 10.0 * 10.0) / 12.0 + middle * middle + 25.0));
        }
    }
}

/// #10998: `about` that finds nothing, or something with no axis, is refused with the reason and
/// gives no value: never the one about a neighbour.
#[test]
fn inertia_about_something_gone_or_without_an_axis_gives_the_reason() {
    let mut s = Session::default();
    let block = inertia_block(&mut s);
    let world = s.world_state().unwrap();
    let named = |mut pick: solidcraft_doc::construct::GeoRef| {
        pick.name_picks(&world);
        serde_json::to_value(&pick).unwrap()
    };
    let edge = named(solidcraft_doc::construct::GeoRef::Edge { at: Vec3::new(20.0, 0.0, 0.0), name: None });
    let vertex = named(solidcraft_doc::construct::GeoRef::Vertex { at: Vec3::ZERO, edges: None });
    assert!(edge["name"].is_string() && vertex["edges"].is_array(), "{edge} {vertex}");
    near(about_axis(&mut s, edge.clone()).0, 1720.0);
    run(&mut s, "component.properties", json!({"component": "root", "about": {"point": vertex}}));

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [100, 0], "major": [110, 0], "minor_radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 10, "body_name": "Oval"}));
    // A small round takes the edge and its corners away: its own edges are 0.3 mm from there.
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 0.3}));
    let refused = |s: &mut Session, about: Value, reason: &str| {
        for (command, params) in [
            ("component.properties", json!({"component": "root", "about": about})),
            ("occurrence.properties", json!({"occurrence": block, "about": about})),
        ] {
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains(reason), "{about}: {error}");
        }
    };
    refused(&mut s, json!({"axis": {"edge": [20, 0, 0]}}), "`about`: no edge at [20, 0, 0]");
    refused(&mut s, json!({"axis": edge}), "`about`: the edge picked is no longer there: pick it again");
    refused(&mut s, json!({"point": {"vertex": [0, 0, 0]}}), "`about`: no vertex at [0, 0, 0]");
    refused(&mut s, json!({"point": vertex}), "`about`: the vertex picked is no longer there: pick it again");
    refused(&mut s, json!({"axis": {"edge": [100, 5, 10]}}), "`about`: the edge is neither straight nor circular");
    refused(&mut s, json!({"axis": {"face": [20, 10, 10]}}), "`about`: the face is not a cylinder, cone or torus");
    refused(&mut s, json!({"axis": {"face": [20, 10, 50]}}), "`about`: no face at [20, 10, 50]");
    refused(&mut s, json!({"axis": {"edge": [20, 20, 0], "body": "Lid"}}), "`about`: no body `Lid`");
    refused(&mut s, json!({"axis": "Hinge"}), "`about`: no axis `Hinge`");
    refused(&mut s, json!({"point": "Middle"}), "`about`: no construction point `Middle`");
    refused(&mut s, json!({"axis": {"dir": [0, 0, 0]}}), "axis needs a non-zero `dir`");
    refused(&mut s, json!({"axis": 7}), "`about.axis` must be X, Y, Z, a construction axis");
    refused(&mut s, json!({"point": {"edge": [20, 20, 0]}}), "`about.point` must be a vertex");
    refused(&mut s, json!({"axis": "X", "point": [0, 0, 0]}), "`about` takes `axis` or `point`, not both");
    refused(&mut s, json!({"frame": "CS1"}), "`about` must be a point [x, y, z] in mm, {\"axis\": …} or {\"point\": …}");
    refused(&mut s, json!([0, 0]), "`about` must be a point [x, y, z] in mm");
}
