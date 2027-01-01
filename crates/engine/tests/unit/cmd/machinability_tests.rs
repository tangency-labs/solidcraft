//! Tests for `inspect.machinability`: bodies built with real commands, the expected findings
//! derived by hand from each fixture's geometry.

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// How many findings of `kind` the reply has.
fn found(r: &Value, kind: &str) -> usize {
    r["issues"].as_array().map_or(0, |a| a.iter().filter(|i| i["kind"] == kind).count())
}

fn close(x: &Value, want: f64) -> bool {
    x.as_f64().is_some_and(|x| (x - want).abs() < 1e-6)
}

/// A plate of `length` x `width` x `height` named `Plate`.
fn plate(s: &mut Session, length: f64, width: f64, height: f64) {
    run(s, "solid.box", json!({"length": length, "width": width, "height": height, "body_name": "Plate"}));
}

/// A rectangular pocket whose floor is at `floor`, cut through the top, with its corner at
/// (x, y): `dx` by `dy`.
fn pocket(s: &mut Session, (x, y): (f64, f64), (dx, dy): (f64, f64), floor: f64) {
    run(s, "solid.box", json!({"length": dx, "width": dy, "height": 100, "corner": [x, y, floor], "operation": "cut"}));
}

/// Round the four vertical corner edges of the pocket at (x, y) of `dx` by `dy`, picked at height `z`.
fn round_corners(s: &mut Session, (x, y): (f64, f64), (dx, dy): (f64, f64), z: f64, radius: f64) {
    let edges = json!([[x, y, z], [x + dx, y, z], [x + dx, y + dy, z], [x, y + dy, z]]);
    run(s, "solid.fillet", json!({"edges": edges, "radius": radius}));
}

#[test]
fn a_pocket_with_square_corners_has_four_sharp_internal_corners() {
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 10.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 4.0);
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(found(&r, "sharp_internal_corner"), 4, "{r}");
    assert_eq!(r["summary"]["sharp_internal_corners"], 4, "{r}");
    assert_eq!(r["summary"]["errors"], 4, "{r}");
    // Machinable from above all the same: every face faces the cutter or stands square to it.
    assert_eq!(r["summary"]["machinable_in_setups"], true, "{r}");
    assert_eq!(r["internal_radii"], json!([]), "{r}");
    assert_eq!(
        (r["machine"].clone(), r["bodies_checked"].clone(), r["setups_used"].clone()),
        (json!("3axis"), json!(["Plate"]), json!([[0.0, 0.0, 1.0]]))
    );
    let corner = r["issues"].as_array().and_then(|a| a.iter().find(|i| i["kind"] == "sharp_internal_corner")).cloned().unwrap_or_default();
    assert_eq!(
        (corner["severity"].clone(), corner["body"].clone(), corner["setup_index"].clone()),
        (json!("error"), json!("Plate"), json!(0)),
        "{corner}"
    );
    assert!(close(&corner["measured_mm"], 0.0) && close(&corner["limit"], 1.5), "{corner}");
    assert!(corner["edge"].is_u64() && corner["message"].is_string(), "{corner}");
}

#[test]
fn more_setups_add_no_corner_to_a_pocket() {
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 10.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 4.0);
    // The floor's edges run along X and Y, setups of a 3+2 machine, but +Z reaches both faces of
    // each. The side setups cannot reach the pocket's inner walls: its four vertical corners stay.
    for machine in ["3plus2", "5axis"] {
        let r = run(&mut s, "inspect.machinability", json!({"machine": machine}));
        assert_eq!(found(&r, "sharp_internal_corner"), 4, "{machine}: {r}");
        assert_eq!(r["summary"]["total_issues"], 4, "{machine}: {r}");
        assert_eq!(r["shadows_checked"], true, "{machine}: {r}");
        assert_eq!(r["thin_walls_checked"], true, "{machine}: {r}");
    }
}

#[test]
fn a_face_a_ray_cannot_test_stops_extra_setups_clearing_corners() {
    let mut s = crate::session();
    plate(&mut s, 80.0, 30.0, 10.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 4.0);
    // A boss with its top rim rounded: a torus face, which a shadow ray cannot be tested against.
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 8, "base": [60, 15, 10], "operation": "join"}));
    // The rim picked at 45°, away from the cylinder's seam.
    run(&mut s, "solid.fillet", json!({"edges": [[63.535534, 18.535534, 18]], "radius": 1}));
    let r = run(&mut s, "inspect.machinability", json!({"machine": "3plus2"}));
    assert_eq!(r["shadows_checked"], false, "{r}");
    // Nothing is cleared without the proof: the pocket's four vertical corners are reported (and,
    // as the floor's edges lie along setups too, those as well).
    assert!(found(&r, "sharp_internal_corner") >= 4, "{r}");
}

#[test]
fn a_surface_body_is_left_out_unless_named() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [-10, -5, -10], "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "D"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [10, 10]], "ids": ["d"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "D", "curves": ["d"], "distance": 10, "direction": "symmetric", "body_name": "T"}));
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(r["bodies_checked"], json!(["Box"]), "{r}");
}

#[test]
fn a_pocket_with_r5_corners_is_machinable() {
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 20.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 5.0);
    round_corners(&mut s, (10.0, 8.0), (20.0, 14.0), 12.0, 5.0);
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(r["summary"]["total_issues"], 0, "{r}");
    assert_eq!(r["summary"]["errors"], 0, "{r}");
    assert_eq!(r["summary"]["machinable_in_setups"], true, "{r}");
    let radii = r["internal_radii"].as_array().cloned().unwrap_or_default();
    assert_eq!(radii.len(), 1, "{r}");
    let g = &radii[0];
    assert!(close(&g["radius_mm"], 5.0) && close(&g["max_depth_mm"], 15.0), "{g}");
    assert_eq!(g["count"], 4, "{g}");
    // Depth 15 over a diameter of 10, the cutter of at most 10 mm.
    assert!(close(&g["max_ld_ratio"], 1.5) && close(&g["min_tool_diameter_mm"], 10.0), "{g}");
    assert!(g.get("matched_tool_mm").is_none(), "no shop cutters were given: {g}");
    assert_eq!(g["faces"].as_array().map(Vec::len), Some(4), "{g}");
    assert_eq!(g["faces"][0]["body"], "Plate", "{g}");
}

#[test]
fn a_deep_pocket_with_r1_corners_is_small_and_slender() {
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 30.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 10.0);
    round_corners(&mut s, (10.0, 8.0), (20.0, 14.0), 20.0, 1.0);
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(found(&r, "small_internal_radius"), 4, "{r}");
    assert_eq!(found(&r, "high_ld_ratio"), 4, "{r}");
    assert_eq!((r["summary"]["small_radii"].clone(), r["summary"]["high_ld"].clone()), (json!(4), json!(4)), "{r}");
    let slender = r["issues"].as_array().and_then(|a| a.iter().find(|i| i["kind"] == "high_ld_ratio")).cloned().unwrap_or_default();
    // 20 mm deep over a diameter of 2 mm.
    assert!(close(&slender["ratio"], 10.0) && close(&slender["measured_mm"], 20.0) && close(&slender["limit"], 5.0), "{slender}");
    assert_eq!(slender["severity"], "warning", "{slender}");
    // The limits are the caller's: at R1 and ratio 10 both are met.
    let loose = run(&mut s, "inspect.machinability", json!({"min_internal_radius_mm": 1, "max_ld_ratio": 10}));
    assert_eq!(loose["summary"]["total_issues"], 0, "{loose}");
}

/// A 40 x 30 x 20 plate with a groove 4 high and 5 deep across its +x face: its roof faces down.
fn grooved(s: &mut Session) {
    plate(s, 40.0, 30.0, 20.0);
    run(s, "solid.box", json!({"length": 10, "width": 40, "height": 4, "corner": [35, -5, 8], "operation": "cut"}));
}

#[test]
fn a_side_groove_is_an_undercut_until_a_lateral_setup_reaches_it() {
    let mut s = crate::session();
    grooved(&mut s);
    let from_above = run(&mut s, "inspect.machinability", json!({}));
    // The roof faces down, and the groove's floor and back wall lie in its shade: three faces.
    assert_eq!(found(&from_above, "undercut"), 3, "{from_above}");
    assert_eq!(from_above["summary"]["machinable_in_setups"], false, "{from_above}");
    let at_of = |i: &Value| -> Vec<f64> { i["location"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default() };
    let undercuts: Vec<Value> =
        from_above["issues"].as_array().map(|a| a.iter().filter(|i| i["kind"] == "undercut").cloned().collect()).unwrap_or_default();
    assert!(undercuts.iter().all(|i| i["severity"] == "error"), "{from_above}");
    // The roof of the groove: z = 12, between x = 35 and 40.
    assert!(undercuts.iter().any(|i| (at_of(i)[2] - 12.0).abs() < 1e-6 && at_of(i)[0] > 34.99 && at_of(i)[0] < 40.01), "{from_above}");
    // A second setup from +x, or a machine that indexes the part, reaches it.
    let lateral = run(&mut s, "inspect.machinability", json!({"setups": [[0, 0, 1], [1, 0, 0]]}));
    assert_eq!(found(&lateral, "undercut"), 0, "{lateral}");
    assert_eq!(lateral["summary"]["machinable_in_setups"], true, "{lateral}");
    assert_eq!(lateral["setups_used"], json!([[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]), "{lateral}");
    for machine in ["3plus2", "5axis"] {
        let r = run(&mut s, "inspect.machinability", json!({"machine": machine}));
        assert_eq!(found(&r, "undercut"), 0, "{machine}: {r}");
        // The groove's edges run along Y, a setup of these machines, but +X reaches both faces
        // of each: more setups add no finding.
        assert_eq!(r["summary"]["total_issues"], 0, "{machine}: {r}");
        assert_eq!(r["machine"], machine, "{r}");
        assert_eq!(r["setups_used"].as_array().map(Vec::len), Some(6), "{r}");
    }
}

/// An 80 x 40 x 20 plate with a 30 x 30 pocket (four R5 corners) and a 20 x 20 pocket with one
/// R2.2 corner, both 15 deep.
fn two_pockets(s: &mut Session) {
    plate(s, 80.0, 40.0, 20.0);
    pocket(s, (5.0, 5.0), (30.0, 30.0), 5.0);
    round_corners(s, (5.0, 5.0), (30.0, 30.0), 12.0, 5.0);
    pocket(s, (50.0, 10.0), (20.0, 20.0), 5.0);
    run(s, "solid.fillet", json!({"edges": [[50, 10, 12]], "radius": 2.2}));
}

#[test]
fn the_radius_that_forces_the_smallest_cutter_is_an_orphan() {
    let mut s = crate::session();
    two_pockets(&mut s);
    let r = run(&mut s, "inspect.machinability", json!({"tool_diameters_mm": [10, 4, 6]}));
    let radii = r["internal_radii"].as_array().cloned().unwrap_or_default();
    assert_eq!(radii.len(), 2, "{r}");
    // Smallest first: R2.2 takes the 4 mm cutter (at most 4.4), R5 the 10 mm.
    assert!(close(&radii[0]["radius_mm"], 2.2) && radii[0]["count"] == 1 && close(&radii[0]["matched_tool_mm"], 4.0), "{r}");
    assert!(close(&radii[1]["radius_mm"], 5.0) && radii[1]["count"] == 4 && close(&radii[1]["matched_tool_mm"], 10.0), "{r}");
    let t = &r["tool_rationalization"];
    assert_eq!(t["required_tools_mm"], json!([4.0, 10.0]), "{r}");
    let orphans = t["orphan_radii"].as_array().cloned().unwrap_or_default();
    assert_eq!(orphans.len(), 1, "{r}");
    let o = &orphans[0];
    // Opened up to R3 the corner takes the 6 mm cutter, the next larger in the shop's list.
    assert!(close(&o["radius_mm"], 2.2) && o["count"] == 1, "{o}");
    assert!(close(&o["forced_tool_mm"], 4.0) && close(&o["next_larger_tool_mm"], 6.0) && close(&o["suggested_radius_mm"], 3.0), "{o}");
    assert_eq!(o["faces"].as_array().map(Vec::len), Some(1), "{o}");
    assert_eq!(found(&r, "no_matching_tool"), 0, "{r}");
}

#[test]
fn a_cutter_set_without_a_small_one_leaves_the_small_radius_unmatched() {
    let mut s = crate::session();
    two_pockets(&mut s);
    let r = run(&mut s, "inspect.machinability", json!({"tool_diameters_mm": [6, 10]}));
    // 2 x 2.2 = 4.4 mm: no cutter of the shop fits.
    assert_eq!(found(&r, "no_matching_tool"), 1, "{r}");
    assert_eq!(r["summary"]["no_matching_tools"], 1, "{r}");
    let radii = r["internal_radii"].as_array().cloned().unwrap_or_default();
    assert!(radii[0].get("matched_tool_mm").is_none(), "{r}");
    assert_eq!(r["tool_rationalization"]["required_tools_mm"], json!([10.0]), "{r}");
    // One cutter is required, so none is an orphan.
    assert_eq!(r["tool_rationalization"]["orphan_radii"], json!([]), "{r}");
    // Without the list, the radii are grouped and nothing is matched.
    let bare = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(bare["tool_rationalization"], json!({"required_tools_mm": [], "orphan_radii": []}), "{bare}");
}

#[test]
fn a_plate_thinner_than_the_limit_has_a_thin_wall() {
    let mut s = crate::session();
    plate(&mut s, 30.0, 20.0, 1.0);
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(found(&r, "thin_wall"), 1, "{r}");
    let wall = r["issues"].as_array().and_then(|a| a.iter().find(|i| i["kind"] == "thin_wall")).cloned().unwrap_or_default();
    assert!(close(&wall["measured_mm"], 1.0) && close(&wall["limit"], 1.5) && wall["severity"] == "warning", "{wall}");
    // The stock's underside is no undercut.
    assert_eq!(found(&r, "undercut"), 0, "{r}");
    let thin_ok = run(&mut s, "inspect.machinability", json!({"min_wall_mm": 0.5}));
    assert_eq!(found(&thin_ok, "thin_wall"), 0, "{thin_ok}");
}

#[test]
fn bodies_are_named_or_taken_visible_and_a_bad_call_is_refused() {
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 10.0);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new", "body_name": "Block"}));
    let all = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(all["bodies_checked"], json!(["Plate", "Block"]), "{all}");
    let one = run(&mut s, "inspect.machinability", json!({"body": "Block"}));
    assert_eq!(one["bodies_checked"], json!(["Block"]), "{one}");
    let two = run(&mut s, "inspect.machinability", json!({"body": "Block", "bodies": ["Plate", "Block"]}));
    assert_eq!(two["bodies_checked"], json!(["Block", "Plate"]), "{two}");
    for p in [
        json!({"body": "Nope"}),
        json!({"machine": "4axis"}),
        json!({"setups": []}),
        json!({"setups": [[0, 0, 0]]}),
        json!({"setups": [[0, 0]]}),
        json!({"min_internal_radius_mm": -1}),
        json!({"max_ld_ratio": 0}),
        json!({"min_wall_mm": "thin"}),
        json!({"tool_diameters_mm": [4, 0]}),
        json!({"tool_diameters_mm": [4, -2]}),
    ] {
        let refused = s.execute("inspect.machinability", &p);
        assert!(matches!(refused, Err(crate::EngineError::BadParams { .. })), "{p}: {refused:?}");
    }
    // Nothing was changed: read-only.
    assert_eq!(run(&mut s, "inspect.machinability", json!({})), all);
}

#[test]
fn no_body_to_check_is_refused() {
    let mut s = crate::session();
    assert!(s.execute("inspect.machinability", &json!({})).is_err());
}

#[test]
fn a_groove_narrower_than_every_shop_cutter_is_a_narrow_gap() {
    let mut s = crate::session();
    // Exact #25862 fixture: a 4 mm groove across a 200 x 100 x 12 plate.
    plate(&mut s, 200.0, 100.0, 12.0);
    run(&mut s, "solid.box", json!({"length": 202, "width": 4, "height": 7, "corner": [-1, 48, 6], "operation": "cut"}));

    // Smallest shop cutter is 6 mm: does not fit the 4 mm groove.
    let r = run(&mut s, "inspect.machinability", json!({"body": "Plate", "min_internal_radius_mm": 3, "tool_diameters_mm": [6, 12]}));
    assert_eq!(found(&r, "narrow_gap"), 1, "{r}");
    assert_eq!(r["summary"]["narrow_gaps"], 1, "{r}");
    assert_eq!(r["summary"]["errors"], 1, "{r}");
    assert_eq!(r["narrow_gaps_checked"], true, "{r}");
    let gap = r["issues"].as_array().and_then(|a| a.iter().find(|i| i["kind"] == "narrow_gap")).cloned().unwrap_or_default();
    assert_eq!((gap["severity"].clone(), gap["body"].clone(), gap["setup_index"].clone()), (json!("error"), json!("Plate"), json!(0)), "{gap}");
    assert!(close(&gap["measured_mm"], 4.0) && close(&gap["limit"], 6.0), "{gap}");
    let faces = gap["faces"].as_array().cloned().unwrap_or_default();
    assert_eq!(faces.len(), 2, "{gap}");
    assert_ne!(faces[0], faces[1], "{gap}");
    assert_eq!(r["tool_rationalization"]["required_tools_mm"], json!([]), "{r}");

    // With a 4 mm cutter in the shop, the 4 mm groove passes and asks for the 4 mm cutter.
    let fits = run(&mut s, "inspect.machinability", json!({"body": "Plate", "min_internal_radius_mm": 3, "tool_diameters_mm": [4, 6, 12]}));
    assert_eq!(found(&fits, "narrow_gap"), 0, "{fits}");
    assert_eq!(fits["summary"]["errors"], 0, "{fits}");
    assert_eq!(fits["tool_rationalization"]["required_tools_mm"], json!([4.0]), "{fits}");

    // Without tool_diameters_mm, the groove is held to twice min_internal_radius_mm (2 * 3 = 6 mm).
    let no_tools = run(&mut s, "inspect.machinability", json!({"body": "Plate", "min_internal_radius_mm": 3}));
    assert_eq!(found(&no_tools, "narrow_gap"), 1, "{no_tools}");
    let warn = no_tools["issues"].as_array().and_then(|a| a.iter().find(|i| i["kind"] == "narrow_gap")).cloned().unwrap_or_default();
    assert_eq!(warn["severity"], "warning", "{warn}");
    assert!(close(&warn["measured_mm"], 4.0) && close(&warn["limit"], 6.0), "{warn}");

    // At min_internal_radius_mm = 2 (twice = 4 mm), the 4 mm groove meets the limit.
    let at_limit = run(&mut s, "inspect.machinability", json!({"body": "Plate", "min_internal_radius_mm": 2}));
    assert_eq!(found(&at_limit, "narrow_gap"), 0, "{at_limit}");
}

#[test]
fn narrow_gaps_cover_boss_channels_and_ignore_rib_separated_grooves() {
    let mut s = crate::session();
    // Base plate with two parallel grooves (4 mm and 8 mm) separated by a 6 mm solid rib,
    // plus two bosses standing 3 mm apart on top.
    plate(&mut s, 100.0, 60.0, 12.0);
    run(&mut s, "solid.box", json!({"length": 102, "width": 4, "height": 7, "corner": [-1, 10, 6], "operation": "cut"}));
    run(&mut s, "solid.box", json!({"length": 102, "width": 8, "height": 7, "corner": [-1, 20, 6], "operation": "cut"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 8, "corner": [10, 40, 12], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 8, "corner": [33, 40, 12], "operation": "join"}));

    // Shop cutters [6, 12]: the 4 mm groove and the 3 mm boss channel are narrow_gap errors,
    // while the 8 mm groove fits the 6 mm cutter (required_tools_mm: [6.0]), and the solid rib
    // between the two grooves prevents a spurious 18 mm outer-to-outer gap from matching 12 mm.
    let r = run(&mut s, "inspect.machinability", json!({"body": "Plate", "tool_diameters_mm": [6, 12]}));
    assert_eq!(found(&r, "narrow_gap"), 2, "{r}");
    let mut widths: Vec<f64> =
        r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "narrow_gap").filter_map(|i| i["measured_mm"].as_f64()).collect();
    widths.sort_by(f64::total_cmp);
    assert_eq!(widths.len(), 2, "{r}");
    assert!((widths[0] - 3.0).abs() < 1e-6 && (widths[1] - 4.0).abs() < 1e-6, "{widths:?}");
    assert_eq!(r["tool_rationalization"]["required_tools_mm"], json!([6.0]), "{r}");

    // An untested blend surface only leaves the gap segments its enclosing box could reach
    // unknown (#24333). The R1 round on the cylinder's top edge lies in x 83..97, y 38..52,
    // z 19..20, and the 4 mm groove's segment runs along y at x = 60, z = 9, so the box rules
    // the round out and the groove is a proven narrow_gap. A box a segment can reach still
    // leaves it unknown: solidcore-kernel's
    // `an_unreadable_face_only_affects_rays_that_reach_its_parameter_net` covers that case.
    let mut s = crate::session();
    plate(&mut s, 120.0, 60.0, 12.0);
    run(&mut s, "solid.box", json!({"length": 122, "width": 4, "height": 7, "corner": [-1, 10, 6], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 8, "base": [90, 45, 12], "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[93.535534, 48.535534, 20]], "radius": 1}));
    let r = run(&mut s, "inspect.machinability", json!({"body": "Plate", "tool_diameters_mm": [6, 12]}));
    assert_eq!(found(&r, "narrow_gap"), 1, "{r}");
    let width = r["issues"].as_array().unwrap().iter().find(|i| i["kind"] == "narrow_gap").and_then(|i| i["measured_mm"].as_f64());
    assert!(width.is_some_and(|w| (w - 4.0).abs() < 1e-6), "{r}");
}

/// The surface kinds of the faces the reply names as not judged, sorted.
fn unjudged_kinds(r: &Value) -> Vec<String> {
    let mut kinds: Vec<String> =
        r["unjudged_faces"].as_array().map_or_else(Vec::new, |a| a.iter().filter_map(|f| f["surface"].as_str().map(str::to_string)).collect());
    kinds.sort();
    kinds
}

#[test]
fn faces_on_a_cone_or_a_sphere_are_named_as_not_judged() {
    // An apex-down cone: its side is not a plane or a cylinder, so it is never judged (not an
    // undercut either, which this check does not change), and the reply must say so.
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 10, "top_radius": 0, "height": 15, "base": [0, 0, 20], "axis": [0, 0, -1], "body_name": "Cone"}));
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(unjudged_kinds(&r), ["cone"], "{r}");
    assert_eq!(r["summary"]["unjudged_faces"], 1, "{r}");
    assert_eq!(r["summary"]["undercuts"], 0, "{r}");
    assert_eq!(r["unjudged_faces"][0]["body"], "Cone", "{r}");
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert_eq!(warnings.len(), 1, "{r}");
    let text = warnings[0].as_str().unwrap_or_default();
    assert!(text.contains("1 face was not judged") && text.contains("1 cone"), "{text}");

    // A sphere is one face on a surface that is not judged.
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 8, "center": [0, 0, 0], "body_name": "Ball"}));
    let r = run(&mut s, "inspect.machinability", json!({"setups": [[0, 0, 1], [1, 0, 0]]}));
    assert_eq!(unjudged_kinds(&r), ["sphere"], "{r}");
    assert_eq!(r["summary"]["unjudged_faces"], 1, "{r}");
    assert_eq!(r["warnings"].as_array().map(Vec::len), Some(1), "{r}");
}

#[test]
fn a_prismatic_body_names_no_unjudged_faces() {
    // Planes and cylinders are judged: a plate with a pocket, and a drilled hole, list none.
    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 10.0);
    pocket(&mut s, (10.0, 8.0), (20.0, 14.0), 4.0);
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 20, "base": [5, 5, -5], "operation": "cut"}));
    let r = run(&mut s, "inspect.machinability", json!({"setups": [[0, 0, 1], [1, 0, 0]]}));
    assert_eq!(r["unjudged_faces"], json!([]), "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert_eq!(r["summary"]["unjudged_faces"], 0, "{r}");
}

/// With no body named, a shown mesh or surface body is not checked, and the reply says so: a clean
/// report of the plate is not one of the whole design. A hidden one is not mentioned.
#[test]
fn a_shown_body_that_is_no_solid_is_named_as_not_checked() {
    let dir = std::env::temp_dir().join(format!("solidcraft-machinability-{}-mesh", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Scan.stl");
    let facet = |v: [[i32; 3]; 3]| {
        let v: String = v.iter().map(|p| format!("vertex {} {} {}\n", p[0] + 100, p[1], p[2])).collect();
        format!("facet normal 0 0 0\nouter loop\n{v}endloop\nendfacet\n")
    };
    let (o, x, y, z) = ([0, 0, 0], [10, 0, 0], [0, 10, 0], [0, 0, 10]);
    let body: String = [[o, y, x], [o, x, z], [o, z, y], [x, y, z]].into_iter().map(facet).collect();
    std::fs::write(&path, format!("solid scan\n{body}endsolid scan\n")).unwrap();

    let mut s = crate::session();
    plate(&mut s, 40.0, 30.0, 10.0);
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(r["warnings"], json!([]), "{r}");
    run(&mut s, "file.insert_mesh", json!({"path": path}));
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(r["bodies_checked"], json!(["Plate"]), "{r}");
    assert_eq!(r["warnings"], json!(["not checked, as only solid bodies are: `Scan` (mesh)"]), "{r}");
    // Named, it is a wrong parameter.
    let named = s.execute("inspect.machinability", &json!({"body": "Scan"}));
    assert!(matches!(&named, Err(crate::EngineError::BadParams { msg, .. }) if msg.contains("needs a solid body")), "{named:?}");
    // Naming the solid asks for it alone.
    let r = run(&mut s, "inspect.machinability", json!({"bodies": ["Plate"]}));
    assert_eq!(r["warnings"], json!([]), "{r}");
    run(&mut s, "browser.visibility", json!({"items": ["Scan"], "visible": false}));
    let r = run(&mut s, "inspect.machinability", json!({}));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #41968: an undercut stays one when the part and its setups are turned together. A pin of radius 2
/// stands half over a pocket: the half of its foot over the pocket faces down, and of the setups from
/// above, from below and from the side none reaches it. From the side alone seven faces are not
/// reached. Turned, a ray toward the cutter can meet the plane of a wall it runs along, by rounding,
/// some 10¹⁵ mm away. The kernel can't place a point there on the wall, and the whole ray was given up.
#[test]
fn an_undercut_is_found_at_every_angle_the_part_is_turned() {
    let checked = |height: f64, degrees: f64, side_only: bool| {
        let mut s = crate::session();
        plate(&mut s, 40.0, 30.0, 10.0);
        pocket(&mut s, (20.0, 10.0), (10.0, 10.0), 5.0);
        run(&mut s, "solid.cylinder", json!({"radius": 2, "height": height, "base": [25, 10, 8], "operation": "join"}));
        if degrees != 0.0 {
            run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{degrees} deg")}));
        }
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let setups = if side_only { json!([[cos, sin, 0]]) } else { json!([[0, 0, 1], [0, 0, -1], [cos, sin, 0]]) };
        let r = run(&mut s, "inspect.machinability", json!({"setups": setups}));
        (r["summary"].clone(), r)
    };
    for (height, degrees) in [3.0, 3.5, 5.0].map(|h| (h, 45.0)).into_iter().chain((1..=17).map(|k| (4.0, 5.0 * f64::from(k)))) {
        for (side_only, undercuts) in [(false, 1), (true, 7)] {
            let (upright, was) = checked(height, 0.0, side_only);
            assert_eq!((&upright["undercuts"], &was["shadows_checked"]), (&json!(undercuts), &json!(true)), "{height} high: {was}");
            let (turned, r) = checked(height, degrees, side_only);
            assert_eq!((turned, &r["shadows_checked"]), (upright, &json!(true)), "{height} high, turned {degrees}, side only: {side_only}: {r}");
        }
    }
}

/// #44835's part: a 40 x 40 x 20 plate with a 20 x 20 pocket 4 mm up from below, its corner at
/// (`x`, 10), and a 10 mm hole 12 mm deep from above at (20, 20), with a 118 degree point or flat.
fn drilled_over_a_pocket(x: f64, pointed: bool) -> Session {
    let mut s = crate::session();
    plate(&mut s, 40.0, 40.0, 20.0);
    run(&mut s, "solid.box", json!({"corner": [x, 10, 0], "length": 20, "width": 20, "height": 4, "operation": "cut"}));
    let mut hole = json!({"position": [20, 20, 20], "diameter": 10, "depth": 12});
    if pointed {
        hole["type"] = json!("drilled");
        hole["tip_angle"] = json!("118 deg");
    }
    run(&mut s, "solid.hole", hole);
    s
}

/// The height of the pointed hole's tip: 12 mm down from 20, then a cone 5 mm in radius with sides
/// 59 degrees off its axis. 4.995697 to a millionth.
fn tip() -> f64 {
    8.0 - 5.0 / 59f64.to_radians().det_tan()
}

/// The thin walls found for the limit `min_wall` from above and below, with the shop's cutters or
/// without. No wall depends on the cutters.
fn walls_under(s: &mut Session, min_wall: f64) -> Vec<Value> {
    let ask = |tools: Value| json!({"setups": [[0, 0, 1], [0, 0, -1]], "tool_diameters_mm": tools, "min_wall_mm": min_wall});
    let [r, bare] = [json!([6, 10]), json!([])].map(|tools| run(s, "inspect.machinability", ask(tools)));
    assert_eq!((&r["thin_walls_checked"], &r["drill_point_walls_checked"], &r["unchecked_walls"]), (&json!(true), &json!(true), &json!([])), "{r}");
    let walls = |r: &Value| -> Vec<Value> { r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "thin_wall").cloned().collect() };
    assert_eq!(walls(&r), walls(&bare));
    assert_eq!(r["summary"]["thin_walls"], json!(walls(&r).len()), "{r}");
    walls(&r)
}

/// Whether `wall` runs `check`-wise from (20, 20, `from`) to (20, 20, `to`) under `limit`, between
/// two faces that hold those points. Between parallel faces the points are anywhere across them.
fn is_wall(s: &mut Session, wall: &Value, check: &str, from: f64, to: f64, limit: f64) {
    assert!(wall["wall_check"] == check && wall["severity"] == "warning" && close(&wall["limit"], limit), "{wall}");
    assert!(close(&wall["measured_mm"], (from - to).abs()), "{wall}");
    let at = |p: &Value| crate::params::vec3(p).unwrap();
    let mut ends = [at(&wall["locations"][0]), at(&wall["locations"][1])];
    let middle = (ends[0] + ends[1]) * 0.5;
    assert!(at(&wall["location"]).dist(middle) < 1e-9, "{wall}");
    assert_eq!(wall["face"], wall["faces"][0], "{wall}");
    let body = s.world_state().unwrap().body("Plate").unwrap().body.clone();
    for (face, p) in wall["faces"].as_array().unwrap().iter().zip(&ends) {
        assert!(body.point_lies_on_face(face.as_u64().unwrap() as usize, *p, 1e-6).unwrap().is_some(), "{wall}");
    }
    if check == "parallel_faces" {
        ends.sort_by(|a, b| b.z.total_cmp(&a.z));
        assert!((ends[0].x, ends[0].y) == (ends[1].x, ends[1].y), "{wall}");
    } else {
        assert!(ends.iter().all(|p| (p.x - 20.0).abs() < 1e-9 && (p.y - 20.0).abs() < 1e-9), "{wall}");
    }
    assert!((ends[0].z - from).abs() < 1e-9 && (ends[1].z - to).abs() < 1e-9, "{wall}");
}

/// #44835: the wall under a drill point is the one on the hole's axis, 4.995697 - 4 = 0.995697 mm,
/// not the one a flat bottom would leave (8 - 4 = 4 mm).
#[test]
fn the_wall_under_a_drill_point_is_checked_along_the_axis() {
    let mut pointed = drilled_over_a_pocket(10.0, true);
    let mut flat = drilled_over_a_pocket(10.0, false);
    assert!((tip() - 4.995_697).abs() < 1e-6);
    for limit in [1.5, 4.1] {
        let walls = walls_under(&mut pointed, limit);
        assert_eq!(walls.len(), 1, "{walls:?}");
        is_wall(&mut pointed, &walls[0], "axial", tip(), 4.0, limit);
        assert!(walls[0]["message"].as_str().is_some_and(|m| m.contains("along the hole's axis")), "{walls:?}");
    }
    assert_eq!(walls_under(&mut pointed, 0.9), Vec::<Value>::new());
    assert_eq!(walls_under(&mut flat, 1.5), Vec::<Value>::new());
    let walls = walls_under(&mut flat, 4.1);
    assert_eq!(walls.len(), 1, "{walls:?}");
    is_wall(&mut flat, &walls[0], "parallel_faces", 8.0, 4.0, 4.1);
}

/// The pocket's floor starts at x = 26, beside the hole's axis: the wall is the 4.995697 mm down to
/// the plate's underside, not the 0.995697 mm to the floor's plane.
#[test]
fn the_wall_under_a_drill_point_ends_on_no_face_the_axis_misses() {
    let mut s = drilled_over_a_pocket(26.0, true);
    assert_eq!(walls_under(&mut s, 4.1), Vec::<Value>::new());
    let walls = walls_under(&mut s, 5.0);
    let axial: Vec<_> = walls.iter().filter(|w| w["wall_check"] == "axial").collect();
    assert_eq!(axial.len(), 1, "{walls:?}");
    is_wall(&mut s, axial[0], "axial", tip(), 0.0, 5.0);
}

/// The finished faces are read, not the hole feature: a part read back from a STEP file answers the
/// same, and a pocket cut deeper later changes the answer, as does undoing it.
#[test]
fn the_wall_under_a_drill_point_follows_the_finished_part() {
    let dir = std::env::temp_dir().join(format!("solidcraft-drill-point-wall-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plate.step");
    run(&mut drilled_over_a_pocket(10.0, true), "file.export_step", json!({"path": path.to_str().unwrap()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path.to_str().unwrap()}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(s.world_state().unwrap().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Plate"]);
    let check = |s: &mut Session, floor: f64| {
        let walls = walls_under(s, 1.5);
        assert_eq!(walls.len(), 1, "{walls:?}");
        is_wall(s, &walls[0], "axial", tip(), floor, 1.5);
    };
    check(&mut s, 4.0);
    run(&mut s, "solid.box", json!({"corner": [10, 10, 0], "length": 20, "width": 20, "height": 4.5, "operation": "cut", "targets": ["Plate"]}));
    check(&mut s, 4.5);
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, 4.0);
}

/// A check stopped while the kernel looks at the drill points failed: it is not a wrong parameter.
#[test]
fn a_stop_at_the_drill_points_is_no_wrong_parameter() {
    let mut s = drilled_over_a_pocket(10.0, true);
    let whole = run(&mut s, "inspect.machinability", json!({}));
    let mut stops = 0;
    for polls in 1.. {
        let (answer, stopped) = solidcraft_kernel::within_polls(polls, || s.execute("inspect.machinability", &json!({})));
        if !stopped {
            assert_eq!(answer.unwrap(), whole);
            break;
        }
        if let Err(e) = answer {
            assert!(matches!(e, crate::EngineError::Other(_)), "{polls}: {e:?}");
            stops += 1;
        }
    }
    assert!(stops > 0);
}
