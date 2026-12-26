use super::*;
use solidcraft_derive::json;

/// The tube of #38420, its bore chamfered at both rims, as `T`.
fn tube(s: &mut Session) {
    for (command, params) in [
        (
            "solid.cylinder",
            json!({"base": [0, 0, -32.706753594840734], "axis": "Z", "radius": 13.712664410468232, "height": 32.706753594840734, "operation": "new", "body_name": "T"}),
        ),
        (
            "solid.cylinder",
            json!({"base": [0, 0, -37.706753594840734], "axis": "Z", "radius": 8.583062867207797, "height": 42.706753594840734, "operation": "cut", "targets": ["T"]}),
        ),
        (
            "solid.chamfer",
            json!({"edges": [[-5.149837720324678, 6.866450293766238, -32.706753594840734], [-5.149837720324678, 6.866450293766238, 0]], "distance": 0.2419697856441168}),
        ),
    ] {
        run(s, command, params);
    }
}

/// The box whose side lies 0.00002 past the bore's wall, made by `operation` (a new body is `B`).
fn side_box(s: &mut Session, operation: &str) {
    let mut params = json!({"corner": [-16.455197292561877, 8.583043086863999, -21.96541447404951], "length": 32.910394585123754, "width": 4.934893164895673, "height": 14.700604008337102, "operation": operation});
    if operation == "new" {
        params["body_name"] = json!("B");
    } else {
        params["targets"] = json!(["T"]);
    }
    run(s, "solid.box", params);
}

/// The volume of the design's one body.
fn one_volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"].as_u64(), Some(1), "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// By hand: the tube less its two chamfers, plus the box, less what both hold (the box's strip of
/// the ring, by circle segments, over the box's height).
const JOINED: f64 = 13_021.387_784;

/// [`JOINED`] and a 4 x 4 x 3 block on the tube's other side, less the part of it inside the tube:
/// 3 times the integral over x from -2 to 2 of sqrt(R² - x²) - (R - 1).
const JOINED_WITH_BLOCK: f64 = 13_057.973_062;

/// #38420: 0.70.0 joined the box to the tube; it was then refused as not a closed solid.
#[test]
fn a_box_a_hair_past_a_chamfered_bore_joins() {
    let mut s = Session::default();
    tube(&mut s);
    side_box(&mut s, "new");
    run(&mut s, "solid.combine", json!({"target": "T", "tools": ["B"], "operation": "join"}));
    let got = one_volume(&mut s);
    assert!((got - JOINED).abs() < 1e-3, "{got}");
}

/// The same join made by the step that makes the box: a Box, and a sketch extruded.
#[test]
fn a_box_a_hair_past_a_chamfered_bore_joins_as_it_is_made() {
    let mut s = Session::default();
    tube(&mut s);
    side_box(&mut s, "join");
    let got = one_volume(&mut s);
    assert!((got - JOINED).abs() < 1e-3, "box step: {got}");

    let mut s = Session::default();
    tube(&mut s);
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, -21.96541447404951], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let (x, front, back) = (16.455197292561877, 8.583043086863999, 13.517936251759672);
    run(&mut s, "sketch.line", json!({"points": [[-x, front], [x, front], [x, back], [-x, back], [-x, front]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 14.700604008337102, "operation": "join", "targets": ["T"]}));
    let got = one_volume(&mut s);
    assert!((got - JOINED).abs() < 1e-3, "extruded: {got}");
}

/// The same join as the second tool of one Combine: the tube it joins was made for this step alone.
#[test]
fn a_box_a_hair_past_a_chamfered_bore_joins_after_another_tool() {
    let mut s = Session::default();
    tube(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-2, -16.712664410468232, -5], "length": 4, "width": 4, "height": 3, "operation": "new", "body_name": "F"}),
    );
    side_box(&mut s, "new");
    run(&mut s, "solid.combine", json!({"target": "T", "tools": ["F", "B"], "operation": "join"}));
    let got = one_volume(&mut s);
    assert!((got - JOINED_WITH_BLOCK).abs() < 1e-3, "{got}");
}

/// `join-*-beside-chamfered-bore-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`): the extruded join and the two-tool Combine above. They open as saved and compute
/// again. The box reaches 0.00002 into the bore, a flat 0.037 wide on the bore's wall: 0.70.0 left
/// that face out (its volume is 7e-6 less), the join now has it. The shape is the same with its
/// surface divided into one face more, so the rebuilt body is shown and nothing is said (#37506).
///
/// Test change (r45, behaviour decision 97): 0.00002 mm is twice scx's resolution, so the missing face is a measured
/// difference: the saved body is kept, that is said, and Undo shows the join. It has three faces
/// more: the flat, and the slivers of the box's top and bottom that stand 0.00002 out of the bore's wall.
#[test]
fn joins_beside_a_chamfered_bore_saved_by_0_70_0_compute_again() {
    for (file, volume, faces) in
        [("join-extruded-beside-chamfered-bore-0.70.0.sc", JOINED, 16), ("join-second-tool-beside-chamfered-bore-0.70.0.sc", JOINED_WITH_BLOCK, 21)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let face_count = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["faces"].as_u64();
        run(&mut s, "doc.open", json!({"path": path}));
        let shown = one_volume(&mut s);
        assert!((shown - volume).abs() < 1e-3, "{file} as saved: {shown}");
        assert_eq!(face_count(&mut s), Some(faces), "{file} as saved");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("T came out differently"), "{file}: {said}");
        let kept = one_volume(&mut s);
        assert!((kept - shown).abs() < 1e-9 && face_count(&mut s) == Some(faces), "{file} kept as saved: {kept}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let rebuilt = one_volume(&mut s);
        assert!((rebuilt - volume).abs() < 1e-5, "{file} computed again: {rebuilt}");
        assert_eq!(face_count(&mut s), Some(faces + 3), "{file} computed again");
    }
}
