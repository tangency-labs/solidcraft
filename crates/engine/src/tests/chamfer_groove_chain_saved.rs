use super::*;

/// The groove from #26005, built the way `chamfer-groove-chain-0.69.0.sc` was saved: a
/// cylinder of radius 10 from z = -40 to 0, a racetrack ring 1.5 to 2.5 wide cut down to
/// the cylinder of radius 9.8, and a 0.1 chamfer of the inner floor edge's tangent chain.
fn groove(s: &mut Session) {
    run(s, "solid.cylinder", json!({"base": [0, 0, -40], "axis": [0, 0, 1], "radius": 10, "height": 40, "body_name": "Part", "name": "Part"}));
    run(s, "sketch.create", json!({"plane": "YZ", "name": "Outer"}));
    run(s, "sketch.slot.center_to_center", json!({"p0": [0, -30], "p1": [0, -10], "width": 5}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Outer", "distance": 11, "body_name": "Band", "name": "Band"}));
    run(s, "sketch.create", json!({"plane": "YZ", "name": "Inner"}));
    run(s, "sketch.slot.center_to_center", json!({"p0": [0, -30], "p1": [0, -10], "width": 3}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Inner", "distance": 11, "operation": "cut", "targets": ["Band"], "name": "Ring"}));
    run(s, "solid.cylinder", json!({"base": [0, 0, -41], "axis": [0, 0, 1], "radius": 9.8, "height": 42, "body_name": "Floor", "name": "Floor"}));
    run(s, "solid.combine", json!({"target": "Band", "tools": ["Floor"], "operation": "cut", "name": "GrooveTool"}));
    run(s, "solid.combine", json!({"target": "Part", "tools": ["Band"], "operation": "cut", "name": "Grooved"}));
    run(s, "solid.chamfer", json!({"edges": [[9.684523775, 1.5, -20]], "distance": 0.1, "body": "Part", "name": "Chamfer"}));
}

/// #26005: `chamfer-groove-chain-0.69.0.sc` was saved by the SolidCraft 0.69.0 release
/// from [`groove`]. 0.69.0 already holds an equal chamfer of a closed chain at every
/// station when the edges' angles differ, so the part is the one built fresh here.
/// Opened, it is shown as saved, and the recheck keeps it without saying it came out
/// differently.
#[test]
fn a_groove_chamfer_saved_by_0_69_0_opens_as_saved() {
    let saved = 12555.902906039306;
    let mut fresh = Session::default();
    groove(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved).abs() < 1e-6, "built here: {now}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-groove-chain-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept: {}", volume(&mut opened));
}
