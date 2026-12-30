//! End-to-end tests for unified wire-harness engine integration:
//! - multi-conductor bundles, auto-OD sizing, colour-coded `CableBody` sweeps + peelable sheath,
//!   and intended intra-bundle / split / clip-bore clash classification (`inspect.interference`,
//!   `inspect.clearance`, `motion.interference`)
//! - obstacle-aware `route.auto` and `route.relax`
//! - full harness DRC in `route.check` (bend, EMI, plating, ampacity, ring-lug, keepouts, B-Rep
//!   clearance, multi-pose sweep)
//! - `route.wireviz.import` → `route.bom` → `route.wireviz.sync` → `route.nailboard.export` →
//!   `route.guide.export` round-trip
//! - `.sc` save/reopen & undo/redo + hostile input fuzzing.

use serde_json::json;

use crate::Session;

fn session(name: &str) -> Session {
    Session::new(solidcraft_doc::Document::new(name))
}

fn run(s: &mut Session, cmd: &str, p: serde_json::Value) -> serde_json::Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} failed: {e}"))
}

#[test]
fn multi_conductor_bundle_auto_od_sheath_and_clash_classification() {
    let mut s = session("MultiConductor");
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J1", "occurrence": "root", "point": [0, 0, 12], "exit_dir": [1, 0, 0],
            "kind": "socket", "pin_count": 3, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 8.0
        }),
    );
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J2", "occurrence": "root", "point": [140, 0, 12], "exit_dir": [-1, 0, 0],
            "kind": "socket", "pin_count": 3, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 8.0
        }),
    );
    run(
        &mut s,
        "route.clip.create",
        json!({
            "name": "CL_1", "occurrence": "root", "point": [70, 0, 12], "axis": [1, 0, 0],
            "mount_normal": [0, 0, 1], "kind": "p_clamp", "bore_id_mm": 8.0, "body": true
        }),
    );

    // Create multi-conductor twisted bundle with peeled sheath and heat-shrink cuffs, no explicit `od`.
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Loom",
            "anchors": [{"port": "J1"}, {"clip": "CL_1"}, {"port": "J2"}],
            "wires": [
                {"id": "W1:1", "gauge": "20 AWG", "color": "RD", "from_pin": 1, "to_pin": 1},
                {"id": "W1:2", "gauge": "20 AWG", "color": "BK", "from_pin": 2, "to_pin": 2},
                {"id": "W1:3", "gauge": "20 AWG", "color": "YE", "from_pin": 3, "to_pin": 3}
            ],
            "lay": {"kind": "twisted", "pitch_mm": 40.0},
            "sheath": {"kind": "pet_braid", "wall_mm": 0.6, "bare_ends_mm": [16.0, 16.0], "windows_mm": [[60.0, 80.0]], "cuff_mm": 6.0}
        }),
    );

    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["wire_count"], 3);
    assert!(listed["routes"][0]["effective_od_mm"].as_f64().unwrap() > 4.5, "{listed}");

    run(&mut s, "route.body", json!({"route": "Loom"}));
    let st = s.world_state().unwrap();
    let cable_bodies: Vec<_> = st
        .bodies
        .iter()
        .filter(|b| matches!(s.doc.feature(b.feature).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::CableBody { .. })))
        .collect();
    // A body for each conductor in its IEC 60757 colour, and a window's two sleeves, each cuffed at
    // both of its ends.
    let mut painted: Vec<String> = cable_bodies.iter().filter_map(|b| b.body.paint()?.name.clone()).collect();
    painted.sort_unstable();
    let cuff = "Heat-Shrink Cuff";
    assert_eq!(painted, ["Black", cuff, cuff, cuff, cuff, "Red", "Sheath", "Sheath", "Yellow"]);
    let colour = |name: &str| cable_bodies.iter().find(|b| b.body.paint().is_some_and(|p| p.name.as_deref() == Some(name))).unwrap().body.color();
    let colours = ["Black", "Red", "Yellow", "Sheath", cuff].map(|name| colour(name).unwrap());
    assert!(colours.iter().enumerate().all(|(i, c)| !colours[..i].contains(c)), "{colours:?}");

    // Any overlap among intra-bundle bodies or inside CL_1's bore must be classified intended.
    let inter = run(&mut s, "inspect.interference", json!({}));
    let unintended: Vec<_> = inter["interferences"].as_array().unwrap().iter().filter(|h| h["intent"].as_str() == Some("unintended")).collect();
    assert!(unintended.is_empty(), "expected 0 unintended clashes, got {unintended:?}");

    // Place a solid obstacle directly intersecting the bundle -> must report unintended clash!
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [35, -5, 2], "body_name": "Obstacle"}));
    let inter2 = run(&mut s, "inspect.interference", json!({}));
    let hits_obs = inter2["interferences"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["intent"].as_str() == Some("unintended") && (h["a"] == "Obstacle" || h["b"] == "Obstacle"));
    assert!(hits_obs, "expected unintended collision with Obstacle: {inter2}");

    // Stepped trunk + branch auto-OD sizing via netlist:
    let mut s2 = session("SteppedTrunk");
    run(
        &mut s2,
        "port.create",
        json!({"name": "J1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [1, 0, 0], "kind": "socket", "pin_count": 4}),
    );
    run(
        &mut s2,
        "port.create",
        json!({"name": "J2", "occurrence": "root", "point": [120, 0, 0], "exit_dir": [-1, 0, 0], "kind": "socket", "pin_count": 2}),
    );
    run(
        &mut s2,
        "port.create",
        json!({"name": "J3", "occurrence": "root", "point": [60, 60, 0], "exit_dir": [0, -1, 0], "kind": "socket", "pin_count": 2}),
    );
    run(
        &mut s2,
        "route.netlist.set",
        json!({
            "cables": {
                "W_A": {"gauge": "16 AWG", "wirecount": 2, "colors": ["RD", "BK"]},
                "W_B": {"gauge": "20 AWG", "wirecount": 2, "colors": ["GN", "WH"]}
            },
            "connections": [
                {"from_refdes": "J1", "from_pin": 1, "cable_id": "W_A", "wire_index": 1, "to_refdes": "J2", "to_pin": 1},
                {"from_refdes": "J1", "from_pin": 2, "cable_id": "W_A", "wire_index": 2, "to_refdes": "J2", "to_pin": 2},
                {"from_refdes": "J1", "from_pin": 3, "cable_id": "W_B", "wire_index": 1, "to_refdes": "J3", "to_pin": 1},
                {"from_refdes": "J1", "from_pin": 4, "cable_id": "W_B", "wire_index": 2, "to_refdes": "J3", "to_pin": 2}
            ]
        }),
    );
    run(
        &mut s2,
        "route.create",
        json!({
            "name": "Trunk",
            "anchors": [{"port": "J1"}, {"occurrence": "root", "point": [60, 0, 0]}, {"port": "J2"}]
        }),
    );
    run(
        &mut s2,
        "route.create",
        json!({
            "name": "Branch",
            "from": {"route": "Trunk", "anchor": 1},
            "anchors": [{"port": "J3"}]
        }),
    );
    let list2 = run(&mut s2, "route.list", json!({}));
    let trunk_od = list2["routes"][0]["effective_od_mm"].as_f64().unwrap();
    let branch_od = list2["routes"][1]["effective_od_mm"].as_f64().unwrap();
    assert_eq!(list2["routes"][0]["wire_count"], 4);
    assert_eq!(list2["routes"][1]["wire_count"], 2);
    assert!(trunk_od > branch_od + 1.0, "trunk {trunk_od} should be thicker than branch {branch_od}");
}

#[test]
fn auto_route_avoids_obstacle_and_relax_eases_kink() {
    let mut s = session("AutoRoute");
    // Central obstacle block between X = -25..25, Y = -25..25, Z = 0..60.
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 60, "corner": [-25, -25, 0], "body_name": "Heatsink"}));
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J_SRC", "occurrence": "root", "point": [-100, 0, 20], "exit_dir": [1, 0, 0],
            "kind": "socket", "stub_length_mm": 10.0
        }),
    );
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J_DST", "occurrence": "root", "point": [100, 0, 20], "exit_dir": [-1, 0, 0],
            "kind": "socket", "stub_length_mm": 10.0
        }),
    );

    let auto = run(
        &mut s,
        "route.auto",
        json!({
            "name": "AutoLoom",
            "from": {"port": "J_SRC"},
            "to": {"port": "J_DST"},
            "od": 6.0,
            "clearance_mm": 4.0,
            "min_bend_factor": 3.0,
            "body": true
        }),
    );
    assert!(auto["length_mm"].as_f64().unwrap() > 205.0, "expected detour around Heatsink: {auto}");
    assert!(auto["clearance_mm"].as_f64().unwrap() > 3.5, "expected clearance: {auto}");
    let inter = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(inter["count"], 0, "auto-routed body must clear Heatsink: {inter}");

    // Now test `route.relax` on a kinked route + a misoriented ring lug.
    let mut s2 = session("Relax");
    run(
        &mut s2,
        "port.create",
        json!({
            "name": "LUG_1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [0, 1, 0],
            "pad_normal": [0, 0, 1], "kind": "lug", "stub_length_mm": 10.0
        }),
    );
    run(
        &mut s2,
        "port.create",
        json!({
            "name": "J_END", "occurrence": "root", "point": [180, 0, 0], "exit_dir": [-1, 0, 0],
            "kind": "socket", "stub_length_mm": 10.0
        }),
    );
    run(
        &mut s2,
        "route.create",
        json!({
            "name": "Kinked",
            "od": 6.0,
            "anchors": [
                {"port": "LUG_1"},
                {"occurrence": "root", "point": [85, 0, 0]},
                {"occurrence": "root", "point": [95, 14, 0]},
                {"occurrence": "root", "point": [105, 0, 0]},
                {"port": "J_END"}
            ]
        }),
    );
    let relaxed = run(&mut s2, "route.relax", json!({"routes": ["Kinked"], "clock_lugs": true}));
    assert!(relaxed["tight_corners_before"].as_u64().unwrap() > 0, "{relaxed}");
    assert_eq!(relaxed["tight_corners_after"], 0, "{relaxed}");
    assert!(!relaxed["lugs_turned"].as_array().unwrap().is_empty(), "expected lug to turn: {relaxed}");
}

#[test]
fn route_check_full_drc_rules_and_motion_sweep() {
    let mut s = session("DrcSuite");
    // Power run (10 AWG) and parallel CAN signal run (22 AWG) only 6 mm apart -> EMI violation!
    // Also a mated pair with Tin vs Gold plating -> plating mismatch, and an overcurrent load!
    run(
        &mut s,
        "port.create",
        json!({"name": "J_P1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [1, 0, 0], "kind": "plug", "plating": "tin", "stub_length_mm": 10.0}),
    );
    run(
        &mut s,
        "port.create",
        json!({"name": "J_P2", "occurrence": "root", "point": [120, 0, 0], "exit_dir": [-1, 0, 0], "kind": "socket", "plating": "gold", "stub_length_mm": 10.0}),
    );
    run(
        &mut s,
        "port.create",
        json!({"name": "J_S1", "occurrence": "root", "point": [0, 7, 0], "exit_dir": [1, 0, 0], "kind": "socket", "stub_length_mm": 10.0}),
    );
    run(
        &mut s,
        "port.create",
        json!({"name": "J_S2", "occurrence": "root", "point": [120, 7, 0], "exit_dir": [-1, 0, 0], "kind": "socket", "stub_length_mm": 10.0}),
    );
    run(
        &mut s,
        "route.netlist.set",
        json!({
            "connectors": {
                "J_P1": {"pincount": 1, "plating": "tin"},
                "J_P2": {"pincount": 1, "plating": "gold"},
                "J_S1": {"pincount": 1, "plating": "tin"},
                "J_S2": {"pincount": 1, "plating": "tin"}
            },
            "cables": {
                "W_PWR": {"gauge": "10 AWG", "wirecount": 1, "colors": ["RD"]},
                "W_CAN": {"gauge": "22 AWG", "wirecount": 1, "colors": ["GN"]}
            },
            "connections": [
                {"from_refdes": "J_P1", "from_pin": 1, "cable_id": "W_PWR", "wire_index": 1, "to_refdes": "J_P2", "to_pin": 1},
                {"from_refdes": "J_S1", "from_pin": 1, "cable_id": "W_CAN", "wire_index": 1, "to_refdes": "J_S2", "to_pin": 1}
            ],
            "mates": [{"a_refdes": "J_P1", "a_pins": [1], "b_refdes": "J_P2", "b_pins": [1]}]
        }),
    );
    run(&mut s, "route.create", json!({"name": "PwrRun", "anchors": [{"port": "J_P1"}, {"port": "J_P2"}]}));
    run(&mut s, "route.create", json!({"name": "CanRun", "anchors": [{"port": "J_S1"}, {"port": "J_S2"}]}));
    run(&mut s, "route.body", json!({"route": "PwrRun"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [55, -5, -5], "body_name": "HitBlock"}));

    let chk = run(
        &mut s,
        "route.check",
        json!({
            "route": "PwrRun",
            "current_pose": true,
            "drc": {
                "check_clearance": true,
                "clearance_mm": 0.0,
                "loads_a": {"W_CAN:1": 25.0},
                "keepout_zones": [{"name": "HotZone", "min": [20, -4, -4], "max": [40, 4, 4], "reason": "heatsink"}]
            }
        }),
    );
    let drc = &chk["drc"];
    assert_eq!(drc["ok"], false, "{drc}");
    let rules: Vec<&str> = drc["findings"].as_array().unwrap().iter().filter_map(|f| f["rule"].as_str()).collect();
    assert!(rules.contains(&"emi_separation"), "missing emi_separation in {rules:?}");
    assert!(rules.contains(&"plating_mismatch"), "missing plating_mismatch in {rules:?}");
    assert!(rules.contains(&"overcurrent"), "missing overcurrent in {rules:?}");
    assert!(rules.contains(&"keepout"), "missing keepout in {rules:?}");
    assert!(!drc["clearance_hits"].as_array().unwrap().is_empty(), "expected B-Rep clearance hit with HitBlock: {drc}");

    // Multi-pose dynamic sweep with DRC:
    let mut s_dyn = session("DynamicDrc");
    run(&mut s_dyn, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s_dyn, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s_dyn, "component.activate", json!({"component": "root"}));
    run(&mut s_dyn, "component.create", json!({"name": "Arm"}));
    run(&mut s_dyn, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 0, 0]}));
    run(&mut s_dyn, "component.activate", json!({"component": "root"}));
    run(&mut s_dyn, "joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": "Base", "b": "Arm"}));
    run(&mut s_dyn, "port.create", json!({"name": "J_A", "occurrence": "Base:1", "point": [10, 10, 10], "exit_dir": [0, 0, 1], "kind": "socket"}));
    run(&mut s_dyn, "port.create", json!({"name": "J_B", "occurrence": "Arm:1", "point": [50, 10, 10], "exit_dir": [0, 0, 1], "kind": "socket"}));
    run(&mut s_dyn, "route.create", json!({"name": "FlexCable", "od": 4.0, "is_dynamic": true, "anchors": [{"port": "J_A"}, {"port": "J_B"}]}));
    let dyn_chk = run(
        &mut s_dyn,
        "route.check",
        json!({
            "route": "FlexCable",
            "joint": "Hinge", "from": 0, "to": 60, "samples": 4,
            "drc": {"check_clearance": false}
        }),
    );
    assert_eq!(dyn_chk["drc"]["poses_checked"], 4);
    assert!(dyn_chk["drc"]["max_delta_l_pct"].is_number(), "{dyn_chk}");
    let dyn_rules: Vec<&str> = dyn_chk["drc"]["findings"].as_array().unwrap().iter().filter_map(|f| f["rule"].as_str()).collect();
    assert!(dyn_rules.contains(&"strain_relief"), "flexing segment without SR clips should flag strain_relief: {dyn_rules:?}");

    // A zone only the turned arm takes the cable into is found, at a pose that is in it.
    let zone = json!({"name": "Swept", "min": [-40, 40, -40], "max": [60, 90, 60]});
    let drc = json!({"check_clearance": false, "keepout_zones": [zone]});
    let in_zone = |found: &serde_json::Value| found["drc"]["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == "keepout").count();
    let still = run(&mut s_dyn, "route.check", json!({"route": "FlexCable", "current_pose": true, "drc": drc}));
    assert_eq!(in_zone(&still), 0, "{still}");
    let swept = run(&mut s_dyn, "route.check", json!({"route": "FlexCable", "joint": "Hinge", "from": 0, "to": 90, "samples": 3, "drc": drc}));
    assert_eq!(in_zone(&swept), 1, "one finding, from the pose where it is worst: {swept}");
    assert_eq!(swept["drc"]["ok"], false);
    let found = swept["drc"]["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "keepout").unwrap();
    assert!(found["message"].as_str().unwrap().contains("at sample 2"), "{found}");
}

#[test]
fn wireviz_bom_sync_nailboard_and_guide_full_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let wv_path = dir.path().join("harness.yml");
    let bom_csv = dir.path().join("bom.csv");
    let nb_svg = dir.path().join("nailboard.svg");
    let nb_pdf = dir.path().join("nailboard.pdf");
    let gd_md = dir.path().join("guide.md");
    let gd_html = dir.path().join("guide.html");

    let yaml = r#"# Preserve this comment!
metadata:
  title: Umbilical Harness
  pn: HARN-005
  revision: G
connectors:
  J1:
    type: Molex Mini-Fit Jr 2P
    pincount: 2
    mpn: 39-01-2020
    plating: tin
    pinlabels: [12V, GND]
  J2:
    type: Molex Mini-Fit Jr 2P
    pincount: 2
    mpn: 39-01-2020
    plating: tin
    pinlabels: [12V, GND]
cables:
  W_PWR:
    gauge: 16 AWG
    length: 0.10 m # placeholder
    wirecount: 2
    colors: [RD, BK]
    type: Silicone High-Flex
connections:
  - [J1: [1, 2], W_PWR: [1, 2], J2: [1, 2]]
"#;
    std::fs::write(&wv_path, yaml).unwrap();

    let mut s = session("Exports");
    let imp = run(&mut s, "route.wireviz.import", json!({"path": wv_path.to_str().unwrap(), "replace": true}));
    assert_eq!((&imp["connectors"], &imp["cables"], &imp["connections"]), (&json!(2), &json!(1), &json!(2)));
    let got = run(&mut s, "route.netlist.get", json!({}));
    assert_eq!(got["metadata"]["pn"], "HARN-005");

    run(
        &mut s,
        "port.create",
        json!({"name": "J1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [1, 0, 0], "kind": "socket", "pin_count": 2}),
    );
    run(
        &mut s,
        "port.create",
        json!({"name": "J2", "occurrence": "root", "point": [200, 0, 0], "exit_dir": [-1, 0, 0], "kind": "socket", "pin_count": 2}),
    );
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Trunk",
            "anchors": [{"port": "J1"}, {"port": "J2"}],
            "sheath": {"kind": "pet_braid", "wall_mm": 0.6}
        }),
    );

    let bom = run(&mut s, "route.bom", json!({"path": bom_csv.to_str().unwrap()}));
    assert_eq!(bom["wires"].as_array().unwrap().len(), 2);
    assert!(bom["total_copper_mass_g"].as_f64().unwrap() > 0.0);
    let csv_text = std::fs::read_to_string(&bom_csv).unwrap();
    assert!(csv_text.contains("W_PWR:1") && csv_text.contains("16 AWG"), "{csv_text}");

    let sync = run(&mut s, "route.wireviz.sync", json!({"path": wv_path.to_str().unwrap(), "dry_run": false}));
    assert_eq!(sync["written"], true);
    assert_eq!(sync["diffs"].as_array().unwrap().len(), 1);
    let updated_yaml = std::fs::read_to_string(&wv_path).unwrap();
    assert!(updated_yaml.contains("# Preserve this comment!"), "{updated_yaml}");
    // The wires twist under the braid and fan out to their pins, so each is a little longer than the
    // 200 mm between them: that * 1.05 slack + 2 * 10 mm strip allowance is over 230 mm, cut at 235.
    let wire_mm = bom["wires"][0]["measured_3d_mm"].as_f64().unwrap();
    assert!(wire_mm > 200.0 && wire_mm < 202.0, "{wire_mm}");
    assert!(updated_yaml.contains("0.235 m"), "{updated_yaml}");

    let svg_res = run(&mut s, "route.nailboard.export", json!({"path": nb_svg.to_str().unwrap()}));
    assert!(svg_res["bytes"].as_u64().unwrap() > 100);
    assert!(std::fs::read_to_string(&nb_svg).unwrap().contains("<svg"));

    let pdf_res = run(&mut s, "route.nailboard.export", json!({"path": nb_pdf.to_str().unwrap()}));
    assert!(pdf_res["bytes"].as_u64().unwrap() > 100);
    assert!(std::fs::read(&nb_pdf).unwrap().starts_with(b"%PDF-"));

    let md_res = run(&mut s, "route.guide.export", json!({"path": gd_md.to_str().unwrap(), "nailboard_file": "nailboard.pdf"}));
    assert!(md_res["bytes"].as_u64().unwrap() > 100);
    assert!(std::fs::read_to_string(&gd_md).unwrap().contains("W_PWR:1"));

    let html_res = run(&mut s, "route.guide.export", json!({"path": gd_html.to_str().unwrap()}));
    assert!(html_res["bytes"].as_u64().unwrap() > 100);
    assert!(std::fs::read_to_string(&gd_html).unwrap().contains("<!DOCTYPE html>"));
}

#[test]
fn harness_save_reopen_and_undo_redo_round_trip() {
    let mut s = session("RoundTrip");
    run(
        &mut s,
        "route.netlist.set",
        json!({
            "metadata": {"title": "Undo Test", "pn": "RT-1"},
            "cables": {"W1": {"gauge": "22 AWG", "wirecount": 2, "colors": ["RD", "BK"]}}
        }),
    );
    assert_eq!(s.doc.route_netlist.cables.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.route_netlist.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.route_netlist.cables.len(), 1);

    run(
        &mut s,
        "route.create",
        json!({
            "name": "Bundle1",
            "anchors": [{"occurrence": "root", "point": [0, 0, 0]}, {"occurrence": "root", "point": [100, 0, 0]}],
            "wires": [{"id": "W1:1", "gauge": "22 AWG", "color": "RD"}],
            "lay": {"kind": "parallel"},
            "sheath": {"kind": "heatshrink", "wall_mm": 0.5, "cuff_mm": 5.0},
            "is_dynamic": true,
            "min_bend_factor": 7.5
        }),
    );
    assert_eq!(s.doc.cable_routes[0].min_bend_factor, Some(7.5));
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let reopened = solidcraft_io::read_design(&bytes).unwrap();
    assert_eq!(reopened.route_netlist, s.doc.route_netlist);
    assert_eq!(reopened.cable_routes, s.doc.cable_routes);
}

#[test]
fn motion_interference_classifies_multi_conductor_bundle_as_intended() {
    let mut s = session("MotionBundle");
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Slider"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"type": "slider", "name": "Slide", "a": "Base", "b": "Slider", "axis": [1, 0, 0]}));
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J1", "occurrence": "Base:1", "point": [10, 10, 20], "exit_dir": [1, 0, 0],
            "kind": "socket", "pin_count": 2, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 6.0
        }),
    );
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J2", "occurrence": "Slider:1", "point": [110, 10, 20], "exit_dir": [-1, 0, 0],
            "kind": "socket", "pin_count": 2, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 6.0
        }),
    );
    run(
        &mut s,
        "route.create",
        json!({
            "name": "FlexBundle",
            "anchors": [{"port": "J1"}, {"port": "J2"}],
            "wires": [
                {"id": "W1:1", "gauge": "20 AWG", "color": "RD", "from_pin": 1, "to_pin": 1},
                {"id": "W1:2", "gauge": "20 AWG", "color": "BK", "from_pin": 2, "to_pin": 2}
            ],
            "lay": {"kind": "twisted", "pitch_mm": 40.0},
            "sheath": {"kind": "pet_braid", "wall_mm": 0.6, "bare_ends_mm": [12.0, 12.0], "cuff_mm": 5.0}
        }),
    );
    run(&mut s, "route.body", json!({"route": "FlexBundle"}));
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Travel",
            "steps": 4,
            "keys": [{"joint": "Slide", "points": [[0, 0], [4, 20]]}]
        }),
    );
    let mi = run(&mut s, "motion.interference", json!({"study": "Travel", "samples": 3}));
    assert_eq!(mi["clear"], true, "intra-bundle conductors & sheath should be intended during motion: {mi}");
    assert!(
        mi["intended"].as_array().is_some_and(|arr| !arr.is_empty()),
        "expected intended intra-bundle pairs reported in motion.interference: {mi}"
    );
}

/// The intent `inspect.interference` gives the overlap of `a` and `b`, in either order.
fn intent(s: &mut Session, a: &str, b: &str) -> Option<String> {
    let found = run(s, "inspect.interference", json!({}));
    let hits = found["interferences"].as_array().unwrap();
    let hit = hits.iter().find(|h| (h["a"] == a && h["b"] == b) || (h["a"] == b && h["b"] == a))?;
    Some(hit["intent"].as_str().unwrap().into())
}

/// The part a port is on may take the cable's end. Another body there, however near the port, may
/// not, and neither may the port's own part where someone decided otherwise.
#[test]
fn a_cable_end_is_meant_to_enter_only_the_part_its_port_is_on() {
    let mut s = session("PortEntry");
    run(&mut s, "solid.box", json!({"length": 10, "width": 12, "height": 12, "corner": [-9, -6, -6], "body_name": "Header"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 12, "height": 12, "corner": [2, -6, -6], "body_name": "Wall"}));
    run(&mut s, "port.create", json!({"name": "J1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [1, 0, 0], "kind": "socket"}));
    run(&mut s, "route.create", json!({"name": "Lead", "od": 4.0, "anchors": [{"port": "J1"}, {"occurrence": "root", "point": [80, 0, 0]}]}));
    let cable = run(&mut s, "route.body", json!({"route": "Lead"}));
    let st = s.world_state().unwrap();
    let body = st.bodies.iter().find(|b| b.name != "Header" && b.name != "Wall").unwrap().name.clone();
    drop(st);

    assert_eq!(intent(&mut s, &body, "Header").as_deref(), Some("intended: cable termination at port `J1`"), "{cable}");
    assert_eq!(intent(&mut s, &body, "Wall").as_deref(), Some("unintended"));
    let check = json!({"route": "Lead", "current_pose": true, "drc": {"check_clearance": true}});
    let hits = run(&mut s, "route.check", check.clone())["drc"]["clearance_hits"].clone();
    let others: Vec<&str> = hits.as_array().unwrap().iter().filter_map(|h| h["other_body"].as_str()).collect();
    assert_eq!(others, ["Wall"], "{hits}");

    run(&mut s, "assembly.clash_review.set", json!({"a": body, "b": "Header", "state": "to_fix"}));
    assert_eq!(intent(&mut s, &body, "Header").as_deref(), Some("unintended"));
    let hits = run(&mut s, "route.check", check)["drc"]["clearance_hits"].clone();
    assert_eq!(hits.as_array().unwrap().len(), 2, "{hits}");
}

/// A cable may hand over to another inside a clip; two that both run on through it fill one bore.
#[test]
fn cables_share_a_clip_only_where_one_ends_there() {
    let meant = "intended: cable transition at clip `CL`";
    let pair = |curve: &str, flex_od: f64, runs_on: bool| {
        let mut s = session("SharedClip");
        run(
            &mut s,
            "route.clip.create",
            json!({"name": "CL", "occurrence": "root", "point": [60, 0, 0], "axis": [1, 0, 0], "kind": "p_clamp", "bore_id_mm": 8.0}),
        );
        let at = |x: i32, y: i32| json!({"occurrence": "root", "point": [x, y, 0]});
        run(&mut s, "route.create", json!({"name": "Fixed", "od": 5.0, "curve": curve, "anchors": [at(0, 0), {"clip": "CL"}, at(120, 0)]}));
        let mut anchors = vec![at(20, 60), json!({"clip": "CL"})];
        if runs_on {
            anchors.push(at(100, -60));
        }
        run(&mut s, "route.create", json!({"name": "Flex", "od": flex_od, "curve": curve, "anchors": anchors}));
        run(&mut s, "route.body", json!({"route": "Fixed"}));
        run(&mut s, "route.body", json!({"route": "Flex"}));
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        (intent(&mut s, &names[0], &names[1]), s)
    };
    for (curve, od) in [("straight", 5.0), ("spline", 4.0)] {
        for (runs_on, expected) in [(false, meant), (true, "unintended")] {
            assert_eq!(pair(curve, od, runs_on).0.as_deref(), Some(expected), "{curve}, runs on: {runs_on}");
        }
    }
    // Smooth cables of one diameter lie in the bore as one cylinder, which the kernel may not
    // intersect. The pair is then said to be unchecked, and the check does not pass.
    let (found, mut s) = pair("spline", 5.0, false);
    if found.is_none() {
        let unchecked = run(&mut s, "inspect.interference", json!({}))["unchecked"].clone();
        assert_eq!(unchecked.as_array().map(Vec::len), Some(1), "{unchecked}");
        let drc = run(&mut s, "route.check", json!({"route": "Flex", "current_pose": true, "drc": {"check_clearance": true}}))["drc"].clone();
        assert_eq!((&drc["ok"], drc["unchecked"].as_array().map(Vec::len)), (&json!(false), Some(1)), "{drc}");
    } else {
        assert_eq!(found.as_deref(), Some(meant));
    }
}

/// Easing a trunk leaves the points its branches start from, and the branches on them, in place.
#[test]
fn relax_keeps_branch_starts_and_their_branches() {
    let mut s = session("RelaxTree");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    run(
        &mut s,
        "route.create",
        json!({"name": "Trunk", "od": 6.0, "anchors": [at(0.0, 0.0), at(45.0, 0.0), at(50.0, 14.0), at(55.0, 0.0), at(120.0, 0.0), at(200.0, 0.0)]}),
    );
    run(&mut s, "route.create", json!({"name": "Branch", "od": 4.0, "from": {"route": "Trunk", "anchor": 4}, "anchors": [at(120.0, 80.0)]}));
    let before = s.doc.cable_routes.clone();
    let start = |s: &Session| s.doc.route_effective_anchors(&s.doc.cable_routes[1]).unwrap()[0].point;
    let split = start(&s);

    let relaxed = run(&mut s, "route.relax", json!({}));
    assert_ne!(s.doc.cable_routes[0].anchors, before[0].anchors, "{relaxed}");
    assert_eq!(start(&s), split, "{:?}", s.doc.cable_routes);
    let from = s.doc.cable_routes[1].from.unwrap();
    assert!(!s.doc.cable_routes[0].anchors[from.anchor].round, "a branch cannot start where the cable cuts the corner");
    let eased = s.doc.cable_routes.clone();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.cable_routes, before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.cable_routes, eased);
}

/// A new way for a saved route is only that: its wires, sheath, diameter and name stay, and what a
/// new way would break is refused.
#[test]
fn auto_route_over_a_saved_route_keeps_what_the_call_leaves_out() {
    let mut s = session("Reroute");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Loom", "od": 9.0, "anchors": [at(0.0, 0.0), at(100.0, 40.0), at(200.0, 0.0)],
            "wires": [{"gauge": "16 AWG", "color": "RD"}, {"gauge": "16 AWG", "color": "BK"}],
            "sheath": {"kind": "pet_braid", "wall_mm": 0.6}, "is_dynamic": true, "min_bend_factor": 7.0
        }),
    );
    let old = s.doc.cable_routes[0].clone();
    run(&mut s, "route.auto", json!({"route": "Loom", "from": at(0.0, 0.0), "to": at(200.0, 0.0)}));
    let new = s.doc.cable_routes[0].clone();
    assert_ne!(new.anchors, old.anchors);
    assert_eq!(solidcraft_doc::routes::CableRoute { anchors: old.anchors.clone(), ..new }, old);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.cable_routes[0], old);

    // The sheath's wall goes round the diameter given; it is not saved as part of it.
    let sheathed = json!({"name": "Plain", "from": at(0.0, 50.0), "to": at(200.0, 50.0), "od": 5.0, "sheath": {"kind": "pet_braid", "wall_mm": 0.6}});
    run(&mut s, "route.auto", sheathed);
    assert_eq!(s.doc.cable_routes[1].od, Some(5.0));

    run(&mut s, "route.create", json!({"name": "Tap", "od": 3.0, "from": {"route": "Loom", "anchor": 1}, "anchors": [at(100.0, 120.0)]}));
    let saved = s.doc.cable_routes.clone();
    for route in ["Tap", "Loom"] {
        let refused = s.execute("route.auto", &json!({"route": route, "from": at(0.0, 0.0), "to": at(200.0, 0.0)}));
        assert!(refused.is_err(), "`{route}` would lose its branch");
        assert_eq!(s.doc.cable_routes, saved);
    }
}

/// What the checks could not look at fails them, and the drawings refuse a harness with a route
/// missing rather than leave it out.
#[test]
fn a_route_that_cannot_be_laid_or_checked_is_never_passed_over() {
    let mut s = session("Unchecked");
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let free = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    run(&mut s, "route.create", json!({"name": "Good", "od": 4.0, "anchors": [free(0.0, 60.0), free(80.0, 60.0)]}));
    run(
        &mut s,
        "route.create",
        json!({"name": "Broken", "od": 4.0, "anchors": [{"occurrence": "Base:1", "point": [10, 10, 10]}, free(100.0, 20.0)]}),
    );

    let check = json!({"route": "Good", "current_pose": true, "drc": {"check_clearance": true}});
    let bare = run(&mut s, "route.check", check.clone())["drc"].clone();
    assert_eq!((&bare["ok"], &bare["unchecked"][0]["item"]), (&json!(false), &json!("Good")), "{bare}");
    run(&mut s, "route.body", json!({"route": "Good"}));
    run(&mut s, "route.body", json!({"route": "Broken"}));
    let swept = run(&mut s, "route.check", check)["drc"].clone();
    assert!(swept["unchecked"].is_null(), "{swept}");

    s.doc_mut().occurrences.clear();
    let refused = s.execute("route.bom", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("Broken"), "{refused}");
    run(&mut s, "route.bom", json!({"routes": ["Good"]}));
}

/// The wires a trunk lists itself run its whole length, past the places its branches start from.
#[test]
fn a_branching_trunk_keeps_the_wires_it_lists_itself() {
    let mut s = session("ListedWires");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Trunk", "anchors": [at(0.0, 0.0), at(100.0, 0.0), at(200.0, 0.0)],
            "wires": [{"gauge": "20 AWG", "color": "RD"}, {"gauge": "20 AWG", "color": "BK"}]
        }),
    );
    run(&mut s, "route.create", json!({"name": "Tap", "od": 3.0, "from": {"route": "Trunk", "anchor": 1}, "anchors": [at(100.0, 80.0)]}));
    let bom = run(&mut s, "route.bom", json!({}));
    assert_eq!(bom["wires"].as_array().unwrap().len(), 2, "{bom}");
}

#[test]
fn hostile_harness_params_never_panic() {
    let mut s = session("Hostile");
    let cases: &[(&str, serde_json::Value)] = &[
        ("route.netlist.set", json!({"cables": {"W1": {"gauge": "not_a_gauge", "wirecount": 1}}})),
        ("route.netlist.set", json!({"cables": {"W1": {"gauge": "22 AWG", "wirecount": 4_000_000_000_u32}}})),
        ("route.netlist.set", json!({"cables": {"W1": {"gauge": "22 AWG", "wirecount": 1, "declared_length_m": -1.0}}})),
        ("route.netlist.set", json!({"connectors": {"J1": {"pincount": 4_000_000_000_u32}}})),
        ("route.auto", json!({"from": {"port": "missing"}, "to": {"port": "missing"}})),
        (
            "route.auto",
            json!({"from": {"occurrence": "root", "point": [0, 0, 0]}, "to": {"occurrence": "root", "point": [100, 0, 0]}, "clearance_mm": -5.0}),
        ),
        ("route.relax", json!({})),
        ("route.bom", json!({"slack_fraction": -1.0})),
        ("route.wireviz.import", json!({})),
        ("route.wireviz.import", json!({"path": "a.yml", "yaml": "cables:"})),
        ("route.wireviz.import", json!({"yaml": "cables:\n  W1: *anchor_forbidden\n"})),
        ("route.wireviz.sync", json!({})),
        ("route.wireviz.sync", json!({"path": "a.yml", "slack_fraction": -1.0})),
        ("route.nailboard.export", json!({})),
        ("route.nailboard.export", json!({"format": "pdf"})),
        (
            "route.create",
            json!({"anchors": [{"occurrence": "root", "point": [0, 0, 0]}, {"occurrence": "root", "point": [50, 0, 0]}], "wires": [{"gauge": "invalid"}]}),
        ),
        (
            "route.create",
            json!({"anchors": [{"occurrence": "root", "point": [0, 0, 0]}, {"occurrence": "root", "point": [50, 0, 0]}], "sheath": {"windows_mm": [[50, 10]]}}),
        ),
    ];
    for (cmd, params) in cases {
        let Err(refused) = s.execute(cmd, params) else { panic!("{cmd}({params}) should be refused") };
        assert!(!matches!(refused, crate::EngineError::Internal(..)), "{cmd}({params}) is a mistake of the caller: {refused:?}");
    }
}

#[test]
fn smooth_tangent_spline_unifies_body_bom_list_check_and_curve_override() {
    let mut s = session("SmoothSpline");
    // Two vertical ports exiting +Z (U-loop arch, like a Z-knee or PCB header jumper).
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J1", "occurrence": "root", "point": [0, 0, 0], "exit_dir": [0, 0, 1],
            "kind": "socket", "pin_count": 2, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 8.0
        }),
    );
    run(
        &mut s,
        "port.create",
        json!({
            "name": "J2", "occurrence": "root", "point": [80, 0, 0], "exit_dir": [0, 0, 1],
            "kind": "socket", "pin_count": 2, "pin_pitch_mm": 3.0, "pin_row_dir": [0, 1, 0], "stub_length_mm": 8.0
        }),
    );
    run(
        &mut s,
        "route.clip.create",
        json!({
            "name": "CL_TOP", "occurrence": "root", "point": [40, 0, 35], "axis": [-1, 0, 0],
            "mount_normal": [0, 0, 1], "kind": "p_clamp", "bore_id_mm": 8.0, "width_mm": 8.0, "body": true
        }),
    );
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Arch",
            "anchors": [{"port": "J1"}, {"clip": "CL_TOP"}, {"port": "J2"}],
            "wires": [
                {"id": "W1:1", "gauge": "20 AWG", "color": "RD", "from_pin": 1, "to_pin": 1},
                {"id": "W1:2", "gauge": "20 AWG", "color": "BK", "from_pin": 2, "to_pin": 2}
            ]
        }),
    );
    run(&mut s, "route.body", json!({"route": "Arch"}));

    let listed = run(&mut s, "route.list", json!({}));
    let list_len = listed["routes"][0]["segment_length_mm"].as_f64().unwrap();
    let checked = run(&mut s, "route.check", json!({"route": "Arch", "current_pose": true, "drc": {"check_clearance": false}}));
    let chord_len = checked["lengths_mm"][0].as_f64().unwrap();
    let routed_len = checked["routed_mm"][0].as_f64().unwrap();
    let bom = run(&mut s, "route.bom", json!({}));
    let bom_3d = bom["wires"][0]["measured_3d_mm"].as_f64().unwrap();

    // Smooth arch with vertical +Z stubs is strictly longer than the straight polyline chords,
    // and route.list and route.check report the exact same 3D spline arc length. The bill's is the
    // wire's own, which leaves the middle of the bundle for its pin.
    assert!(routed_len > chord_len + 4.0, "expected smooth arch > straight chords: routed={routed_len} chord={chord_len}");
    assert!((list_len - routed_len).abs() < 1e-4, "route.list {list_len} != route.check {routed_len}");
    assert!(bom_3d > routed_len && bom_3d < 1.005 * routed_len, "route.bom {bom_3d}, route.check {routed_len}");

    // Explicit `curve: "straight"` switches back to straight polyline; `curve: null` restores auto.
    run(&mut s, "route.edit", json!({"route": "Arch", "curve": "straight"}));
    let listed_s = run(&mut s, "route.list", json!({}));
    assert_eq!(listed_s["routes"][0]["curve"], "straight");
    let straight_len = listed_s["routes"][0]["segment_length_mm"].as_f64().unwrap();
    assert!((straight_len - chord_len).abs() < 1e-4, "straight={straight_len} chord={chord_len}");
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let reopened = solidcraft_io::read_design(&bytes).unwrap();
    assert_eq!(reopened.cable_routes[0].curve, Some(solidcraft_doc::routes::RouteCurve::Straight));
    run(&mut s, "route.edit", json!({"route": "Arch", "curve": null}));
    let listed_auto = run(&mut s, "route.list", json!({}));
    assert!(listed_auto["routes"][0].get("curve").is_none());
    assert!((listed_auto["routes"][0]["segment_length_mm"].as_f64().unwrap() - routed_len).abs() < 1e-4);
}

/// A smooth trunk cut at its splits is the same cable: its pieces add up to the whole length every
/// command reports, and an edit of a branch lays the trunk's body as a fresh evaluation would.
#[test]
fn a_smooth_trunk_agrees_with_its_pieces_and_follows_its_branches() {
    let mut s = session("SmoothTree");
    let at = |x: f64, y: f64, z: f64| json!({"occurrence": "root", "point": [x, y, z]});
    for (name, point, exit) in [("J1", [0, 0, 0], [0, 0, 1]), ("J2", [160, 0, 0], [0, 0, 1])] {
        run(&mut s, "port.create", json!({"name": name, "occurrence": "root", "point": point, "exit_dir": exit, "kind": "socket", "pin_count": 2}));
    }
    run(
        &mut s,
        "route.clip.create",
        json!({"name": "CL", "occurrence": "root", "point": [110, 0, 45], "axis": [-1, 0, 0], "kind": "p_clamp", "bore_id_mm": 8.0, "width_mm": 8.0}),
    );
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Trunk", "anchors": [{"port": "J1"}, at(50.0, 0.0, 40.0), {"clip": "CL"}, {"port": "J2"}],
            "wires": [{"gauge": "20 AWG", "color": "RD"}, {"gauge": "20 AWG", "color": "BK"}]
        }),
    );
    run(
        &mut s,
        "route.create",
        json!({"name": "Tap", "od": 12.0, "curve": "spline", "from": {"route": "Trunk", "anchor": 1}, "anchors": [at(60.0, 70.0, 60.0)]}),
    );
    run(&mut s, "route.body", json!({"route": "Trunk"}));

    let trunk_mm = |s: &mut Session| {
        let listed = run(s, "route.list", json!({}))["routes"][0]["segment_length_mm"].as_f64().unwrap();
        let checked = run(s, "route.check", json!({"route": "Trunk", "current_pose": true}))["routed_mm"][0].as_f64().unwrap();
        let wire = run(s, "route.bom", json!({}))["wires"][0]["measured_3d_mm"].as_f64().unwrap();
        assert!((listed - checked).abs() < 1e-4, "route.list {listed} != route.check {checked}");
        // The wire's own length: it fans out to its pins at both ends.
        assert!(wire > checked && wire < 1.005 * checked, "route.bom {wire}, route.check {checked}");
        checked
    };
    let volume =
        |s: &Session| -> f64 { s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().volume).sum() };
    let (before, was) = (trunk_mm(&mut s), volume(&s));
    // The branch is heavier than the trunk's far side, so the trunk runs smoothly into it.
    run(&mut s, "route.edit", json!({"route": "Tap", "anchors": [at(120.0, -90.0, -10.0)]}));
    let (after, now) = (trunk_mm(&mut s), volume(&s));
    assert!((after - before).abs() > 0.01, "the trunk turns with its branch: {before} and {after}");
    let fresh = volume(&Session::new((*s.doc).clone()));
    assert!((now - was).abs() > 1e-3 && (now - fresh).abs() < 1e-6 * fresh, "volume {was} to {now}, evaluated afresh {fresh}");
}

/// A cable drawn before there were smooth routes keeps its corners though an anchor has a
/// direction, checked from its anchors or as saved.
#[test]
fn a_direction_alone_does_not_make_a_route_smooth() {
    let mut s = session("Directed");
    let anchors = json!([
        {"occurrence": "root", "point": [0, 0, 0], "direction": [0, 0, 1]},
        {"occurrence": "root", "point": [50, 0, 0]},
        {"occurrence": "root", "point": [50, 40, 0]}
    ]);
    run(&mut s, "route.create", json!({"name": "Lead", "od": 3.0, "anchors": anchors}));
    let listed = run(&mut s, "route.list", json!({}))["routes"][0]["segment_length_mm"].as_f64().unwrap();
    assert!((listed - 90.0).abs() < 1e-9, "{listed}");
    let checked = run(&mut s, "route.check", json!({"anchors": anchors, "current_pose": true}));
    let routed = checked["routed_mm"][0].as_f64().unwrap_or_else(|| panic!("no length: {checked}"));
    assert!((routed - 90.0).abs() < 1e-9, "{checked}");
}

/// Short, tight smooth routes off a real wire harness: phase wires that fan out onto their pins
/// 19 mm after leaving the trunk, and a fuse lead that folds back twice between a clip and its
/// socket. Each makes sound bodies, one for a wire.
#[test]
fn tight_smooth_routes_have_sound_bodies() {
    let mut s = session("Tight");
    let at = |x: f64, y: f64, z: f64| json!({"occurrence": "root", "point": [x, y, z]});
    for (name, point, exit, pins, stub) in [
        ("HALL", [254.0, -163.0, 65.0], [0.0, -1.0, 0.0], 5, 5.0),
        ("HUB", [326.0, -176.5, 104.0], [-0.550_085, 0.330_051, -0.767_119], 8, 8.0),
        ("PHASE", [292.0, -170.0, 65.5], [0.789_007, -0.263_002, 0.555_245], 3, 5.0),
        ("FUSE", [104.0, 187.5, 55.0], [-1.0, 0.0, 0.0], 1, 3.0),
    ] {
        let port = json!({"name": name, "occurrence": "root", "point": point, "exit_dir": exit, "kind": "socket", "pin_count": pins, "stub_length_mm": stub});
        run(&mut s, "port.create", port);
    }
    run(
        &mut s,
        "route.clip.create",
        json!({"name": "CL", "occurrence": "root", "point": [82.0, 187.5, 54.7], "axis": [-1, 0, 0], "kind": "printed_saddle", "bore_id_mm": 4.0}),
    );
    let trunk = [json!({"port": "HALL"}), at(256.0, -182.0, 64.5), at(292.0, -185.0, 63.0), at(307.0, -174.0, 76.0)];
    run(&mut s, "route.create", json!({"name": "Hall", "od": 3.4, "anchors": trunk}));
    let from = json!({"route": "Hall", "anchor": 3});
    run(&mut s, "route.create", json!({"name": "Motor", "od": 8.7, "from": from, "anchors": [{"port": "HUB"}]}));
    let wires: Vec<_> = (1..=3).map(|pin| json!({"id": format!("P:{pin}"), "gauge": "12 AWG", "od_mm": 3.5, "color": "YE", "to_pin": pin})).collect();
    let lay = json!({"kind": "parallel"});
    run(
        &mut s,
        "route.create",
        json!({"name": "Phase", "from": from, "anchors": [{"port": "PHASE"}], "wires": wires, "lay": lay, "min_bend_factor": 2.0}),
    );
    let lead = [at(60.0, 92.5, 67.929), json!({"clip": "CL"}), at(46.0, 114.0, 68.0), at(51.5, 144.0, 74.5), json!({"port": "FUSE"})];
    let wire = json!([{"id": "F:1", "gauge": "18 AWG", "od_mm": 2.05, "color": "RD", "to_pin": 1}]);
    run(&mut s, "route.create", json!({"name": "Fuse", "anchors": lead, "wires": wire, "min_bend_factor": 2.0}));
    for (route, od, bodies) in [("Phase", 3.5_f64, 3), ("Fuse", 2.05, 1)] {
        let had = s.world_state().unwrap().bodies.len();
        run(&mut s, "route.body", json!({"route": route}));
        assert_eq!(s.world_state().unwrap().bodies.len(), had + bodies, "{route}");
        let listed = run(&mut s, "route.list", json!({}));
        let long = listed["routes"].as_array().unwrap().iter().find(|r| r["name"] == route).unwrap()["segment_length_mm"].as_f64().unwrap();
        for body in s.world_state().unwrap().bodies.iter().skip(had) {
            let volume = solidcraft_kernel::measure_mass(&body.body).unwrap().volume;
            let straight = std::f64::consts::PI * od * od / 4.0 * long;
            assert!((volume / straight - 1.0).abs() < 0.1, "{route}: {volume} for {straight}");
        }
    }
}

/// Wires are cut to the length a cable is set to hold, not to the straight between its anchors, and
/// a sheath is as long as what it covers.
#[test]
fn a_cable_of_set_length_is_cut_and_covered_as_it_is_laid() {
    let mut s = session("SetLength");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    let wires = json!([{"gauge": "20 AWG", "color": "RD"}]);
    run(&mut s, "route.create", json!({"name": "Slack", "anchors": [at(0.0, 0.0), at(100.0, 0.0)], "lengths": [130.0], "od": 2.0, "wires": wires}));
    let measured = run(&mut s, "route.bom", json!({}))["wires"][0]["measured_3d_mm"].as_f64().unwrap();
    assert!((measured - 130.0).abs() < 0.2, "{measured}");

    let mut s = session("Covered");
    let sheath = json!({"kind": "pet_braid", "wall_mm": 0.6, "bare_ends_mm": [20.0, 20.0]});
    run(&mut s, "route.create", json!({"name": "Loom", "anchors": [at(0.0, 0.0), at(100.0, 0.0)], "wires": wires, "sheath": sheath}));
    let bom = run(&mut s, "route.bom", json!({"slack_fraction": 0.0, "round_mm": 1.0}));
    let rows = bom["coverings"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{bom}");
    assert!((rows[0]["cut_length_mm"].as_f64().unwrap() - 60.0).abs() < 1.0 + 1e-6, "{bom}");
}

/// A cable too short for its anchors has no shape: it is said to be unchecked and is in no bill,
/// never measured as the straight lines between its anchors.
#[test]
fn a_refused_layout_is_not_replaced_by_straight_lines() {
    let mut s = session("TooShort");
    let at = |x: f64| json!({"occurrence": "root", "point": [x, 0.0, 0.0]});
    let wires = json!([{"gauge": "20 AWG", "color": "RD"}]);
    run(&mut s, "route.create", json!({"name": "Short", "anchors": [at(0.0), at(100.0)], "lengths": [120.0], "od": 2.0, "wires": wires}));
    s.doc_mut().cable_routes[0].lengths = Some(vec![60.0]);
    let refused = s.execute("route.bom", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("Short"), "{refused}");
    let checked = run(&mut s, "route.check", json!({"route": "Short", "current_pose": true, "drc": {}}))["drc"].clone();
    assert_eq!((&checked["ok"], &checked["unchecked"][0]["item"]), (&json!(false), &json!("Short")), "{checked}");
}

/// Two branches from one place, each with its own wires, both have all of them.
#[test]
fn branches_that_share_a_split_keep_their_own_wires() {
    let mut s = session("SharedSplit");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    let wire = |color: &str| json!({"gauge": "20 AWG", "color": color});
    run(&mut s, "route.create", json!({"name": "Trunk", "od": 6.0, "anchors": [at(0.0, 0.0), at(100.0, 0.0), at(200.0, 0.0)]}));
    let from = json!({"route": "Trunk", "anchor": 1});
    run(&mut s, "route.create", json!({"name": "Up", "curve": "straight", "from": from, "anchors": [at(100.0, 80.0)], "wires": [wire("RD")]}));
    run(
        &mut s,
        "route.create",
        json!({"name": "Down", "curve": "straight", "from": from, "anchors": [at(100.0, -50.0)], "wires": [wire("BK"), wire("YE")]}),
    );
    let bom = run(&mut s, "route.bom", json!({}));
    let mut lengths: Vec<_> = bom["wires"].as_array().unwrap().iter().map(|w| w["measured_3d_mm"].as_f64().unwrap().round()).collect();
    lengths.sort_by(f64::total_cmp);
    assert_eq!(lengths, [50.0, 50.0, 80.0], "{bom}");
}

/// A lug eased round on its stud moves the cable on it: an installation accepted before is no
/// longer how it lies.
#[test]
fn relax_that_turns_a_lug_clears_the_accepted_installation() {
    let mut s = session("LugTurn");
    let port = |name: &str, x: f64, exit: [f64; 3], kind: &str| json!({"name": name, "occurrence": "root", "point": [x, 0, 0], "exit_dir": exit, "kind": kind, "pad_normal": [0, 0, 1], "stub_length_mm": 12.0});
    run(&mut s, "port.create", port("LUG", 0.0, [-1.0, 0.1, 0.0], "lug"));
    run(&mut s, "port.create", port("J", 120.0, [-1.0, 0.0, 0.0], "socket"));
    run(&mut s, "route.create", json!({"name": "Power", "od": 6.0, "anchors": [{"port": "LUG"}, {"port": "J"}]}));
    let spans = vec![solidcraft_doc::routes::AcceptedSpan { length_mm: 120.0, points: vec![crate::Vec3::ZERO, crate::Vec3::X * 120.0] }];
    let accepted =
        solidcraft_doc::routes::AcceptedInstallation { spans, anchors: vec![crate::Vec3::ZERO, crate::Vec3::X * 120.0], directions: Vec::new() };
    s.doc_mut().cable_routes[0].accepted = Some(accepted);
    let relaxed = run(&mut s, "route.relax", json!({}));
    assert_eq!(relaxed["lugs_turned"].as_array().map(Vec::len), Some(1), "{relaxed}");
    assert!(s.doc.cable_routes[0].accepted.is_none());
}

/// Where a bundle splits, each wire of the trunk ends just where it goes on in its branch, and a
/// split cable's parts add up to the whole.
#[test]
fn conductors_run_on_through_a_split() {
    let mut s = session("SplitFan");
    let at = |x: f64, y: f64| json!({"occurrence": "root", "point": [x, y, 0.0]});
    for (name, point, exit, pins) in [("J1", [0, 0, 0], [1, 0, 0], 2), ("J2", [160, 0, 0], [-1, 0, 0], 1), ("J3", [150, 70, 0], [-1, 0, 0], 1)] {
        let port = json!({"name": name, "occurrence": "root", "point": point, "exit_dir": exit, "kind": "socket", "pin_count": pins});
        run(&mut s, "port.create", port);
    }
    let cable = |color: &str| json!({"gauge": "20 AWG", "wirecount": 1, "colors": [color]});
    run(
        &mut s,
        "route.netlist.set",
        json!({
            "cables": {"A": cable("RD"), "B": cable("BK")},
            "connections": [
                {"from_refdes": "J1", "from_pin": 1, "cable_id": "A", "wire_index": 1, "to_refdes": "J2", "to_pin": 1},
                {"from_refdes": "J1", "from_pin": 2, "cable_id": "B", "wire_index": 1, "to_refdes": "J3", "to_pin": 1}
            ]
        }),
    );
    run(&mut s, "route.create", json!({"name": "Trunk", "curve": "spline", "anchors": [{"port": "J1"}, at(80.0, 0.0), {"port": "J2"}]}));
    run(&mut s, "route.create", json!({"name": "Tap", "curve": "spline", "from": {"route": "Trunk", "anchor": 1}, "anchors": [{"port": "J3"}]}));

    let doc = &s.doc;
    let mat_of = |occ: &[u64]| doc.placement_frame(occ).ok();
    // The first and last point of each wire of each part of the harness.
    let mut wires: Vec<(String, bool, [crate::Vec3; 2])> = Vec::new();
    for route in &doc.cable_routes {
        let anchors = doc.route_effective_anchors(route).unwrap();
        let placed: Vec<_> = anchors.iter().map(|a| (a.point, a.direction)).collect();
        let tangents = solidcraft_doc::route_branch_tangents(doc, route, &mat_of);
        let sharp = solidcraft_feature_route::Sharp::Refused;
        let path = solidcraft_doc::evaluate_route(doc, route, &anchors, &placed, &tangents, &mat_of, None, sharp).unwrap();
        let places = solidcraft_doc::route_split_places(doc, route, &mat_of);
        let spans = doc.route_span_conductors(route);
        let mut whole = 0.0;
        for span in &spans {
            let (from, to) = path.stations(span.start_anchor, span.end_anchor).unwrap();
            whole += to - from;
            let bundle = solidcraft_doc::laid_route_span(doc, route, &anchors, &path, span, &places, &mat_of).unwrap();
            for (spec, wire) in span.conductors.iter().zip(&bundle.wires) {
                let ends = [wire.spans.first().unwrap().start(), wire.spans.last().unwrap().end()];
                wires.push((spec.wire_id.clone(), route.name == "Trunk" && span.start_anchor == 0, ends));
            }
        }
        assert!((whole - path.total_length_mm()).abs() < 1e-9, "{}: {whole}", route.name);
    }
    assert_eq!(wires.len(), 4, "{wires:?}");
    let mut met = Vec::new();
    for (id, _, [_, end]) in wires.iter().filter(|(_, trunk, _)| *trunk) {
        let (.., [start, _]) = wires.iter().find(|(other, trunk, _)| other == id && !trunk).unwrap();
        assert!(cad_geom::harness_drc::point_distance(*end, *start) < 1e-6, "{id} jumps from {end:?} to {start:?}");
        met.push(*end);
    }
    assert!(cad_geom::harness_drc::point_distance(met[0], met[1]) > 1.0, "side by side: {met:?}");
}

/// A sleeve thinner than the slack usually left inside it is still a hollow one of its own wall.
#[test]
fn a_thin_sheath_is_as_thick_as_it_says() {
    let mut s = session("ThinWall");
    let at = |x: f64| json!({"occurrence": "root", "point": [x, 0.0, 0.0]});
    let sheath = json!({"kind": "pet_braid", "wall_mm": 0.1});
    run(&mut s, "route.create", json!({"name": "Thin", "od": 4.0, "anchors": [at(0.0), at(100.0)], "sheath": sheath}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!((listed["routes"][0]["effective_od_mm"].as_f64().unwrap() - 4.2).abs() < 1e-9, "{listed}");
    run(&mut s, "route.body", json!({"route": "Thin"}));
    let st = s.world_state().unwrap();
    let sleeve = st.bodies.iter().find(|b| b.body.paint().is_some_and(|p| p.name.as_deref() == Some("Sheath"))).unwrap();
    let volume = solidcraft_kernel::measure_mass(&sleeve.body).unwrap().volume;
    let ring = |inner: f64| std::f64::consts::PI * (2.1 * 2.1 - inner * inner) * 100.0;
    assert!(volume > ring(2.05) && volume < ring(2.0), "{volume}");
}

/// Moving a clip two routes meet at lays the bodies a fresh evaluation does: the wires' way
/// through the routes is read again.
#[test]
fn a_moved_clip_lays_the_wires_as_a_fresh_evaluation() {
    let mut s = session("ClipMove");
    for (name, point, exit) in [("J1", [0, 0, 0], [1, 0, 0]), ("J2", [160, 0, 0], [-1, 0, 0])] {
        let port = json!({"name": name, "occurrence": "root", "point": point, "exit_dir": exit, "kind": "socket", "pin_count": 1});
        run(&mut s, "port.create", port);
    }
    let clip = json!({"name": "CL", "occurrence": "root", "point": [80, 0, 0], "axis": [1, 0, 0], "kind": "p_clamp", "bore_id_mm": 8.0});
    run(&mut s, "route.clip.create", clip);
    run(
        &mut s,
        "route.netlist.set",
        json!({
            "cables": {"W": {"gauge": "20 AWG", "wirecount": 1, "colors": ["RD"]}},
            "connections": [{"from_refdes": "J1", "from_pin": 1, "cable_id": "W", "wire_index": 1, "to_refdes": "J2", "to_pin": 1}]
        }),
    );
    run(&mut s, "route.create", json!({"name": "Left", "curve": "spline", "anchors": [{"port": "J1"}, {"clip": "CL"}]}));
    run(&mut s, "route.create", json!({"name": "Right", "curve": "spline", "anchors": [{"clip": "CL"}, {"port": "J2"}]}));
    run(&mut s, "route.body", json!({"route": "Left"}));
    run(&mut s, "route.body", json!({"route": "Right"}));
    let volume = |s: &Session| -> Vec<f64> {
        s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().volume).collect()
    };
    let was = volume(&s);
    run(&mut s, "route.clip.edit", json!({"clip": "CL", "point": [70, 25, 0]}));
    let now = volume(&s);
    let fresh = volume(&Session::new((*s.doc).clone()));
    assert_eq!((was.len(), now.len()), (2, 2));
    assert!(was.iter().zip(&now).all(|(a, b)| (a - b).abs() > 1e-3), "{was:?} to {now:?}");
    assert!(now.iter().zip(&fresh).all(|(a, b)| (a - b).abs() < 1e-6 * b), "{now:?}, evaluated afresh {fresh:?}");
}
