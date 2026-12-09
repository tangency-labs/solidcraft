use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn bottom_rounds() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"2 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Rectangle"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[25,25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12.5,0,0],[25,12.5,0],[12.5,25,0],[0,12.5,0]], "radius":"2 mm"}));
    s
}

fn volume(s: &mut Session) -> f64 {
    let value = run(s, "inspect.measure", json!({}));
    assert_eq!(value["body_count"], 1);
    let state = s.model.state();
    let body = &state.body("Block").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    value["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn issue1557_fillet_recomputes_and_survives_undo_and_reload() {
    for edges in [json!([[25, 0, 6]]), json!([[25, 0, 6], [24.287266336668306, 0.7127336633316916, 0.48266373325510686]])] {
        let mut s = bottom_rounds();
        let before = volume(&mut s);
        let out = run(&mut s, "solid.fillet", json!({"edges":edges, "radius":"corner_radius"}));
        let id = out["feature"].as_u64().unwrap();
        let after = volume(&mut s);
        assert!(after < before - 1.0);
        assert_eq!(s.doc.features.len(), 4);
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-6);
        run(&mut s, "edit.redo", json!({}));
        assert!((volume(&mut s) - after).abs() < 1e-6);
        run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"1 mm"}));
        let smaller = volume(&mut s);
        assert!(smaller > after && smaller < before);
        assert!(run(&mut s, "timeline.inspect", json!({"feature":id}))["error"].is_null());
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
        assert!((volume(&mut reopened) - smaller).abs() < 1e-6);
        assert_eq!(reopened.doc.features.len(), 4);
    }
}

#[test]
fn issue1557_failed_radius_keeps_the_existing_rounds() {
    let mut s = bottom_rounds();
    let before = s.doc.to_json();
    let v = volume(&mut s);
    let undo = s.undo.len();
    assert!(s.execute("solid.fillet", &json!({"edges":[[25,0,6]], "radius":"1000 mm"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    assert!((volume(&mut s) - v).abs() < 1e-6);
}

/// Volume of the one body, which must be valid.
fn valid_volume(s: &mut Session, body: &str) -> f64 {
    let state = s.model.state();
    let b = &state.body(body).unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// A round that builds takes material off and leaves a valid body; one the kernel can't build is
/// refused in the app's own words, never with a bare blend status.
fn rounds_or_says_why(s: &mut Session, body: &str, params: Value) {
    let before = valid_volume(s, body);
    match s.execute("solid.fillet", &params) {
        Ok(_) => {
            let after = valid_volume(s, body);
            assert!(after < before, "{after} vs {before}");
        }
        Err(e) => {
            let e = e.to_string();
            assert!(!e.contains("status 1001") && !e.contains("Fillet Corner Error"), "{e}");
        }
    }
}

/// A 4 mm round on a block's top edge where a 10 mm boss stands across that edge (its axis 1 mm
/// inside it) runs along the edge and ends at the boss wall. Today SMLib's corner fails
/// ("Fillet Corner Error: Corner Geometry Computation Failure", status 1001)
/// ([T-95](https://tickets.solidcraft.io/t/95), #17590).
#[test]
fn a_round_on_an_edge_a_boss_stands_across_ends_at_the_boss() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 25, "corner": [-35, -20, 0], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, -19, 23], "operation": "join", "targets": ["Block"]}));
    rounds_or_says_why(&mut s, "Block", json!({"edges": [[-25, -20, 25]], "radius": 4}));
}

/// A 6 mm round on the circle where a 120 mm tube stands on its 180 mm flange, picked across
/// from a 22 mm pipe that straddles the tube's wall. The cylinder's seam, 0.6131 radians from
/// +X, splits the tube's wall and its rim there; it is the surface's parameterisation, not an
/// edge of the part, so the round follows the rim across it with the tangent chain on or off.
/// Both rounds stop at the pipe's sharp crossings
/// ([T-96](https://tickets.solidcraft.io/t/96), #17591, #26811).
#[test]
fn a_tube_to_flange_round_crosses_the_tube_seam_with_the_tangent_chain() {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let (tube_radius, pipe_radius, pipe_offset, round_radius) = (60.0_f64, 11.0_f64, 66.0_f64, 6.0);
    // At radius r, the pipe covers angles within
    // acos((r² + offset² − pipe_radius²) / (2 · r · offset)) of +X.
    let steps = 20_000;
    let step = FRAC_PI_2 / f64::from(steps);

    for tangent_chain in [false, true] {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "solid.cylinder", json!({"diameter": 180, "height": 6, "body_name": "Flange"}));
        run(s, "solid.cylinder", json!({"diameter": 120, "height": 80, "operation": "join", "targets": ["Flange"]}));
        run(s, "solid.cylinder", json!({"diameter": 22, "height": 74, "base": [66, 0, 6], "operation": "join", "targets": ["Flange"]}));
        let before = valid_volume(s, "Flange");
        let mut fillet = json!({"edges": [[-60, 0, 6]], "radius": 6});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        let added = valid_volume(s, "Flange") - before;

        // The circular section adds height R(1 − sin t) at r = tube_radius + R(1 − cos t).
        // Integrate height × r × angular span × dr, where dr = R sin t dt.
        let expected = (0..steps)
            .map(|i| {
                let t = (f64::from(i) + 0.5) * step;
                let r = tube_radius + round_radius * (1.0 - t.cos());
                let blocked = ((r * r + pipe_offset * pipe_offset - pipe_radius * pipe_radius) / (2.0 * r * pipe_offset)).acos();
                let span = TAU - 2.0 * blocked;
                r * span * round_radius * (1.0 - t.sin()) * round_radius * t.sin()
            })
            .sum::<f64>()
            * step;
        assert!((added - expected).abs() < 1e-3, "tangent_chain = {tangent_chain}: {added} vs {expected}");
    }
}

/// A 1.5 mm round on the vertical edge of a shallow (about 176°) outline corner where a pocket's
/// wall starts, so the edge ends on the pocket's floor, runs up to that floor. Without the pocket
/// it builds. With it the tangent chain takes the pocket wall's edge above the floor too, and the
/// two rounds meet at the floor in a step, which the kernel does not build yet: it is refused in
/// words (it failed with "Fillet Corner Error: Unable to Make Topology", status 1001)
/// ([T-103](https://tickets.solidcraft.io/t/103), #17600).
#[test]
fn a_round_on_an_outline_edge_ending_at_a_pocket_floor_builds() {
    let mut s = outline_with_pocket();
    rounds_or_says_why(&mut s, "Plate", json!({"edges": [[300, 150, 10]], "radius": 1.5}));
}

/// The plate of the test above: a shallow (about 176°) outline corner at (300, 150), its vertical
/// edge split at z = 25 by a pocket's floor, the pocket's wall on x = 300.
fn outline_with_pocket() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [500, 0], [500, 150], [300, 150], [100, 135], [0, 135]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 40, "body_name": "Plate"}));
    // 15 deep from the top, one wall on x = 300, open through the side at y = 150.
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "center": [330, 137, 35], "operation": "cut", "targets": ["Plate"]}));
    s
}

/// The two halves of that vertical edge, below and above the floor, rounded together (picked, or
/// the lower one with its tangent chain) meet the floor's two edges side by side at
/// (300, 150, 25), where they would end in a step: refused at that point, saying so, with the
/// part left as it was.
#[test]
fn two_rounds_side_by_side_at_a_pocket_floor_corner_are_refused_saying_why() {
    for tangent_chain in [true, false] {
        let mut s = outline_with_pocket();
        let before = s.doc.to_json();
        let edges = if tangent_chain { json!([[300, 150, 10]]) } else { json!([[300, 150, 10], [300, 150, 32]]) };
        let e = s.execute("solid.fillet", &json!({"edges": edges, "radius": 1.5, "tangent_chain": tangent_chain})).unwrap_err().to_string();
        assert!(e.contains("not supported yet") && e.contains("at (300.000, 150.000, 25.000)"), "{e}");
        assert!(e.contains("two rounds side by side round a vertex of four edges would meet in a step there"), "{e}");
        assert!(!e.contains("status 1001") && !e.contains("Fillet Corner Error"), "{e}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A cylinder of diameter `d` and height `h` with a square notch cut into its top rim (4.8 x 4.8
/// for d = 40, scaled with d), its top face's outer loop rounded with radius `r`. Returns the
/// volume before and after the round.
fn notched_rim_round(d: f64, h: f64, r: f64) -> (f64, f64) {
    let k = d / 40.0;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": d, "height": h, "operation": "new", "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NotchSketch1", "offset": h}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0.0, 20.0 * k], "corner": [2.4 * k, 22.4 * k]}));
    run(&mut s, "sketch.finish", json!({}));
    let notch = json!({"sketch": "NotchSketch1", "distance": 20.0 * k, "direction": "negative", "operation": "cut", "targets": ["Base"]});
    run(&mut s, "solid.extrude", notch);
    let measure = |s: &mut Session| {
        let value = run(s, "inspect.measure", json!({}));
        assert_eq!(value["body_count"], 1, "{value}");
        assert_eq!(value["bodies"][0]["closed"], true, "{value}");
        assert_eq!(value["bodies"][0]["notes"], json!([]), "{value}");
        let state = s.model.state();
        let body = &state.body("Base").unwrap().body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        value["total"]["volume_mm3"].as_f64().unwrap()
    };
    let before = measure(&mut s);
    let rim = [-18.7938524157 * k, -6.84040286651 * k, h];
    let edges = json!([rim, [2.4 * k, 18.8 * k, h], [-2.4 * k, 18.8 * k, h], [0.0, 17.6 * k, h]]);
    let out = s.execute("solid.fillet", &json!({"edges": edges, "radius": r, "body": "Base"}));
    if let Err(e) = out {
        panic!("d {d} h {h} r {r}: {e}");
    }
    (before, measure(&mut s))
}

/// #18543: the top loop of a cylinder with a square notch in its rim (the rim, then in and out
/// around the notch) is rounded, at the sizes it was refused at with "the fillet is larger than
/// the faces beside its edges allow; no smaller radius builds either". A convex round of radius r
/// along a loop of length L takes (1 - pi/4) r^2 L; the loop is the rim less the notch's mouth
/// plus the notch's three walls, about 2 pi R + 4.7 k for notch scale k.
/// (A long thin one, d 1 x 1000, is still refused: "the rounds would leave openings".)
#[test]
fn issue18543_the_top_loop_of_a_cylinder_with_a_notch_in_its_rim_is_rounded() {
    for (d, h, r) in [(40.0, 60.0, 1.0), (40.0, 60.0, 0.3), (3.0, 4.5, 0.075), (1.0, 1.5, 0.025), (1200.0, 1800.0, 30.0)] {
        let (before, after) = notched_rim_round(d, h, r);
        let k = d / 40.0;
        let full = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * (std::f64::consts::PI * d + 4.7 * k);
        let taken = before - after;
        assert!(taken > 0.5 * full && taken < 1.2 * full, "d {d} h {h} r {r}: took {taken} of about {full}");
    }
}

/// A 2 thick wall, 30 x 2 x 10: past 1 mm its two top edges' rounds overlap on the 2 wide top.
fn wall() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"top_radius", "expression":"0.5 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Wall"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[30,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Wall"}));
    s
}

/// #17926: a fillet the kernel refuses fails with the kernel call's stable code beside its
/// error, a kernel kind (not one the operations library decided). The same failure, from a new
/// fillet or from an existing one whose parameter changed, has the same code, in the command's
/// error and in the timeline's result; a fillet that builds has none.
#[test]
fn a_refused_fillet_carries_the_kernel_calls_code() {
    let mut s = wall();
    let edges = json!([[15, 0, 10], [15, 2, 10]]);
    let e = s.execute("solid.fillet", &json!({"edges":edges, "radius":"1.5 mm"})).unwrap_err();
    let code = e.error_code().cloned().unwrap_or_else(|| panic!("no code: {e}"));
    assert_ne!(code.kind, 0, "{code}");
    assert_eq!(code.call, "blend", "{code}");

    let out = run(&mut s, "solid.fillet", json!({"edges":edges, "radius":"top_radius"}));
    let id = out["feature"].as_u64().unwrap();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_null() && inspected.get("error_code").is_none(), "{inspected}");
    s.execute("parameters.change", &json!({"name":"top_radius", "expression":"1.8 mm"})).ok();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_string(), "{inspected}");
    let timeline_code = &inspected["error_code"];
    assert_eq!(timeline_code["call"], code.call.as_str(), "{inspected}");
    assert_eq!(timeline_code["kind"], code.kind, "{inspected}");
    assert_eq!(timeline_code["operation"], code.operation.as_str(), "{inspected}");
    let doc = run(&mut s, "document.inspect", json!({"timeline":"summary"}));
    let row = doc["timeline"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap();
    assert_eq!(&row["error_code"], timeline_code, "{row}");
}

/// #22148: a failure's code carries its class into the timeline JSON. A can (a cylinder of radius
/// 10, open at its top) shelled thicker than its radius is refused by the operations library
/// itself, before the kernel builds anything ("the wall may be too thick: no room for a cavity
/// could be shown inside the body", kind 0, `NoRoom`); solidcore classes only its own errors, so
/// the class is `unclassed`, in the command's error and in the timeline JSON, in full and in
/// short. (The
/// kernel's classes reach the code through the same copy: `solidcraft_kernel::failure`'s tests.)
#[test]
fn a_failures_class_reaches_the_timeline_json() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"wall", "expression":"2 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Can"}));
    let before = s.doc.as_ref().clone();
    let e = s.execute("solid.shell", &json!({"faces": [[0, 0, 20]], "thickness": 12})).unwrap_err();
    let code = e.error_code().cloned().unwrap_or_else(|| panic!("no code: {e}"));
    assert_eq!((code.kind, code.operation.as_str()), (0, "NoRoom"), "{code}: {e}");
    assert_eq!(code.class, "unclassed", "{code}: {e}");

    let mut s = Session::new(before);
    let out = run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": "wall"}));
    let id = out["feature"].as_u64().unwrap();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_null() && inspected.get("error_code").is_none(), "{inspected}");
    s.execute("parameters.change", &json!({"name":"wall", "expression":"12 mm"})).ok();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert_eq!(inspected["error_code"], json!({"call": code.call, "kind": 0, "operation": "NoRoom", "class": "unclassed"}), "{inspected}");
    for detail in [json!(true), json!("summary")] {
        let doc = run(&mut s, "document.inspect", json!({"timeline":detail}));
        let row = doc["timeline"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap();
        assert_eq!(row["error_code"], inspected["error_code"], "{detail}: {row}");
    }
    // a kernel class reaches the reply as the code names it, never as `unclassed`
    for class in ["refusal", "defect", "port_failure"] {
        let code = solidcraft_kernel::ErrorCode { call: "blend".into(), kind: 6, operation: "blend::op".into(), class: class.into() };
        let reply = crate::schema::inspect::ErrorCodeReply::from(&code);
        assert_eq!(json!(reply)["class"], class);
    }
}

/// The application checks surface regularity as well as closure. The three-sided end of
/// this inside round must be a trimmed plane even where its arc is tangent to a side.
#[test]
fn inside_round_at_a_pocket_opening_passes_the_face_geometry_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":75,"width":75,"height":75,"body_name":"Block"}));
    let mut edges = Vec::new();
    for a in [0.0, 75.0] {
        for b in [0.0, 75.0] {
            edges.extend([[37.5, a, b], [a, 37.5, b], [a, b, 37.5]]);
        }
    }
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":edges,"radius":5}));
    run(&mut s, "solid.box", json!({"length":65,"width":65,"height":65,"corner":[5,0,5],"body_name":"Pocket"}));
    run(&mut s, "solid.combine", json!({"target":"Block","tools":["Pocket"],"operation":"cut"}));
    let measure = |s: &mut Session| run(s, "inspect.measure", json!({"bodies":["Block"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let before = measure(&mut s);
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":[[5,32.5,5]],"radius":2}));
    let gained = measure(&mut s) - before;
    assert!((gained - 65.0 * (4.0 - std::f64::consts::PI)).abs() < 1e-5, "{gained}");
}

/// #2663: three equal rounds meeting at one box corner remove three quarter-square
/// strips and the part of the corner cube outside the remaining spherical octant.
#[test]
fn three_rounds_at_one_box_corner_have_the_analytic_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":30,"width":20,"height":15,"corner":[0,0,0],"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":[[15,0,0],[0,10,0],[0,0,7.5]],"radius":2}));
    let pi = std::f64::consts::PI;
    let r = 2.0_f64;
    let expected = 9000.0 - (65.0 - 3.0 * r) * r * r * (1.0 - pi / 4.0) - r * r * r * (1.0 - pi / 6.0);
    let measured = valid_volume(&mut s, "Block");
    assert!((measured - expected).abs() < 1e-6, "{measured} vs {expected}");
    let result = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(result["bodies"][0]["closed"], true);
    assert_eq!(result["bodies"][0]["face_types"]["cylinder"], 3);
    assert_eq!(result["bodies"][0]["face_types"]["sphere"], 1);
}

/// Synthetic 3-edge notch corner case: a 16 mm thick block with a bottom notch (x = 0..16,
/// height 6 mm, top corners R = 2.5) gets R = 1 outline fillets on both front (y = 0) and
/// back (y = 16) faces, then R = 1 fillets on the two straight bottom notch edges along y.
/// The tangent chain passes across the four R = 1 end arcs on the existing R = 1 cylinders
/// and must close cleanly into corner balls rather than refusing as a collapsed offset.
#[test]
fn bottom_notch_edges_fillet_at_matching_radius_between_outline_fillets() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 36, "width": 16, "height": 20, "body_name": "Block"}));
    // Sketch on y = 16 with x_dir = +X, y_dir = +Z (normal = -Y) so a +16 mm cut spans y = 0..16.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 16, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    let offset = 2.5 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [0.0, 3.5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0.0, 3.5], "end": [2.5, 6.0], "through": [2.5 - offset, 3.5 + offset]}));
    run(&mut s, "sketch.line", json!({"points": [[2.5, 6.0], [13.5, 6.0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [13.5, 6.0], "end": [16.0, 3.5], "through": [13.5 + offset, 3.5 + offset]}));
    run(&mut s, "sketch.line", json!({"points": [[16.0, 3.5], [16.0, 0.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[16.0, 0.0], [0.0, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "cut"}));

    // Step 1: R = 1 notch outline fillets on both y = 0 and y = 16 faces.
    run(&mut s, "solid.fillet", json!({"body": "Block", "edges": [[0.0, 0.0, 1.75], [0.0, 16.0, 1.75]], "radius": 1}));
    let before = volume(&mut s);

    // Step 2: R = 1 on the two straight bottom notch edges along y.
    run(&mut s, "solid.fillet", json!({"body": "Block", "edges": [[0.0, 8.0, 0.0], [16.0, 8.0, 0.0]], "radius": 1}));
    let after = volume(&mut s);
    assert!(after < before, "expected fillet material removal: {after} < {before}");
}

/// #26082: cutting a target with a tab whose rounded rod tongue carries an exact-round cylinder
/// support rotated 90° from the recogniser's x-axis must certify on boolean re-import (`12` faces,
/// closed) and match its `solid.mirror` image's volume.
#[test]
fn combine_cut_with_rounded_rod_tongue_tab_certifies_and_matches_mirror() {
    let build_and_cut = |use_mirror: bool| -> (f64, u64, bool) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4.6, "width": 6.4, "height": 3.0, "corner": [16.5, 5.55, 0.0], "body_name": "Tab"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 1.7, "width": 0.85, "height": 1.7, "corner": [17.95, 4.7, 0.9], "operation": "join", "targets": ["Tab"]}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({
                "edges": [[19.65, 5.125, 2.6], [17.95, 5.125, 2.6], [17.95, 5.125, 0.9], [19.65, 5.125, 0.9]],
                "radius": "0.85 mm",
                "body": "Tab",
            }),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[18.8, 4.7, 2.6]], "radius": "0.85 mm", "body": "Tab"}));
        let tool_name = if use_mirror {
            let mirrored = run(&mut s, "solid.mirror", json!({"bodies": ["Tab"], "plane": "XZ", "operation": "new_body"}));
            mirrored["created_bodies"][0].as_str().unwrap().to_owned()
        } else {
            "Tab".to_owned()
        };
        run(&mut s, "solid.cylinder", json!({"radius": 14.0, "height": 4.0, "body_name": "Disc"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ear"}));
        run(
            &mut s,
            "sketch.line",
            json!({
                "points": [
                    [8.018636363540313, 11.476126126411692],
                    [16.5, 5.55],
                    [21.1, 5.55],
                    [21.1, -5.55],
                    [16.5, -5.55],
                    [8.018636363540313, -11.476126126411692],
                ],
                "closed": true,
            }),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Ear", "profiles": [0], "operation": "join", "targets": ["Disc"], "distance": "4 mm"}));
        run(&mut s, "solid.combine", json!({"target": "Disc", "tools": [tool_name], "operation": "cut", "keep_tools": true}));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Disc"]}));
        let body = &m["bodies"][0];
        (body["volume_mm3"].as_f64().unwrap(), body["faces"].as_u64().unwrap(), body["closed"].as_bool().unwrap())
    };

    solidcraft_kernel::rigor::following_designs(|| {
        let (vol, faces, closed) = build_and_cut(false);
        let (mir_vol, mir_faces, mir_closed) = build_and_cut(true);
        assert!(closed, "cut result must be closed");
        assert!(mir_closed, "mirrored cut result must be closed");
        assert_eq!(faces, 12, "cut result face count");
        assert_eq!(mir_faces, 9, "mirrored cut result face count");
        assert!((vol - 2858.306).abs() < 1e-2, "expected ~2858.306 mm³, got {vol}");
        assert!((vol - mir_vol).abs() < 1e-4, "original volume {vol} must match mirrored volume {mir_vol}");
    });
}

/// #26081: a revolved stepped shaft whose outer circular shoulder edge is rounded with a radius
/// (`0.6 mm`) that exceeds the narrow planar annulus (`0.59975 mm`) left by an inner concave
/// round (`1.8 mm`) rolls cleanly onto the concave torus instead of failing with a corner
/// geometry error.
#[test]
fn revolved_shaft_shoulder_round_rolls_over_narrow_annulus_onto_torus() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 2.095], [0, 2.095], [0, 4.49475], [-6, 4.49475], [-6, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "x", "angle": "360 deg", "name": "Rev", "body_name": "Shaft"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0.0, 2.095, 0.0]], "radius": 1.8, "name": "F1", "turn": "mitre"}));
    let before = valid_volume(&mut s, "Shaft");
    run(&mut s, "solid.fillet", json!({"edges": [[0.0, 4.49475, 0.0]], "radius": 0.6, "name": "F2", "turn": "mitre"}));
    let after = valid_volume(&mut s, "Shaft");
    assert!(after < before, "expected material removal: {after} < {before}");
    // Analytic Pappus volume for r_small=2.095, h_small=10, r_big=4.49475, h_big=6, r1=1.8, r2=0.6.
    assert!((after - 527.490_965_506_658).abs() < 1e-6, "volume {after}");
}

/// [T-4536](https://tickets.solidcraft.io/t/4536): a rim that is one tangent chain with a sliver
/// edge in it, as a spline rim built over a rounded one was left with an edge 0.15 µm long. Here a
/// stadium, two half circles of radius 5 joined by straight sides 0.1 µm long, extruded 10. A
/// sliver's middle, which is all an app can record for it (the Fillet dialog's tangent chain lists
/// every edge of the chain), lies within the pick's reach of both its ends, where the arcs carry on,
/// so the pick was refused as a point where 2 edges meet. A fillet or chamfer with tangent
/// propagation rounds the whole rim whichever of those edges the pick is, so it stands; without
/// propagation it is still ambiguous, and so is a variable radius, which starts from the picked edge.
#[test]
fn a_pick_on_a_sliver_edge_of_a_tangent_rim_stands_for_that_rim() {
    let side = 1e-4;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 5], "through": [-5, 0], "end": [0, -5]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -5], [side, -5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [side, -5], "through": [5.0 + side, 0], "end": [side, 5]}));
    run(&mut s, "sketch.line", json!({"points": [[side, 5], [0, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Stadium"}));
    let sliver = json!([side / 2.0, 5, 10]);
    let edges = s.model.state().body("Stadium").map(|b| b.mesh().edges.iter().filter(|e| e.iter().all(|p| (p.z - 10.0).abs() < 1e-9)).count());
    assert_eq!(edges, Some(4), "the top rim is two arcs and two slivers");
    for (cmd, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        let picks = super::edge_points(&s, &json!({"edges": [sliver], size: 0.5}), cmd).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(picks.points.len(), 1, "{cmd}");
        for apart in [json!({"tangent_chain": false}), json!({"type": "variable", "radius2": 1, "start": [-5, 0, 10]})] {
            let mut p = json!({"edges": [sliver], size: 0.5});
            for (k, v) in apart.as_object().into_iter().flatten() {
                p[k] = v.clone();
            }
            let Err(e) = super::edge_points(&s, &p, cmd) else { panic!("{cmd} {apart}: the pick is taken") };
            assert!(e.to_string().contains("edges meet"), "{cmd} {apart}: {e}");
        }
    }
}

/// A cylinder (radius 100, height 100) with a slanted flat, the plane y + 0.4 z = 60. The flat
/// meets the cylinder along two edges that are mirror images in the plane x = 0, and the part is
/// its own mirror image there, so a round takes the same volume off either edge. The cylinder's
/// seam, 0.6131 radians from +X, runs from the bottom rim up to the +X edge 6.9 mm from the
/// edge's lower end, and splits that edge in two there. The +X round was refused from radius 4.91
/// up as larger than its faces allow, and at every radius with the tangent chain off, because the
/// picked piece ran on into the piece past the seam (#26811).
#[test]
fn a_round_on_a_slanted_flat_s_edge_beside_the_cylinder_seam_equals_its_mirror_image() {
    let rounded = |x: f64, radius: f64, tangent_chain: bool| {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "solid.cylinder", json!({"radius": 100, "height": 100, "body_name": "Part"}));
        run(s, "sketch.create", json!({"plane": "YZ", "name": "Side"}));
        run(s, "sketch.line", json!({"closed": true, "points": [[100, -100], [-20, 200], [200, 200], [200, -100]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Side", "distance": 400, "direction": "symmetric", "operation": "cut", "targets": ["Part"]}));
        let mut fillet = json!({"body": "Part", "edges": [[x, 40, 50]], "radius": radius});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        valid_volume(s, "Part")
    };
    for radius in [4.91, 10.0] {
        let mirror = rounded(-91.652, radius, true);
        for tangent_chain in [true, false] {
            let got = rounded(91.652, radius, tangent_chain);
            assert!((got - mirror).abs() < 1e-6 * mirror, "R{radius}, tangent_chain = {tangent_chain}: {got} vs the -X edge's {mirror}");
        }
    }
}

/// A 0.5 mm round with the tangent chain on, on the rim where a flat cut meets a revolved collar
/// whose outside steps out through a concave arc, a 30° cone line and a convex arc. The cut's
/// slanted flat runs all but parallel to the cone line, so the chain runs over all three faces;
/// the round was refused with "Fillet Surface Computation Failure" (status 1001) (#28718). The
/// chain rounds the picked edge and the edges tangent to it, so it takes off more than the picked
/// edge alone, and the same cut on the far side of the axis, the mirror image across x = 0 with
/// no revolve seam in it, takes off the same.
#[test]
fn a_collar_cut_all_but_parallel_to_its_cone_step_is_rounded_along_the_tangent_chain() {
    let removed = |side: f64, tangent_chain: bool| {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Collar"}));
        run(s, "sketch.line", json!({"points": [[7, 0], [9.5, 0], [9.5, 5.0]], "closed": false}));
        run(s, "sketch.arc.three_point", json!({"start": [9.5, 5.0], "end": [9.700962, 5.75], "through": [9.551111, 5.388229]}));
        run(s, "sketch.line", json!({"points": [[9.700962, 5.75], [10.799038, 7.651924]], "closed": false}));
        run(s, "sketch.arc.three_point", json!({"start": [10.799038, 7.651924], "end": [11, 8.401924], "through": [10.948889, 8.013695]}));
        run(s, "sketch.line", json!({"points": [[11, 8.401924], [11, 30], [7, 30], [7, 0]], "closed": false}));
        run(s, "sketch.finish", json!({}));
        run(
            s,
            "solid.revolve",
            json!({"sketch": "Collar", "axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Collar", "profiles": [{"point": [8, 20]}]}),
        );
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Flat"}));
        run(
            s,
            "sketch.line",
            json!({"points": [[side * 9.0, -1], [side * 11.0, -1], [side * 11.0, 8.633975], [side * 9.334936, 5.75]], "closed": false}),
        );
        run(s, "sketch.arc.three_point", json!({"start": [side * 9.334936, 5.75], "end": [side * 9.0, 4.5], "through": [side * 9.085185, 5.147048]}));
        run(s, "sketch.line", json!({"points": [[side * 9.0, 4.5], [side * 9.0, -1]], "closed": false}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Flat", "through_all": true, "direction": "symmetric", "operation": "cut", "targets": ["Collar"]}));
        let before = valid_volume(s, "Collar");
        let mut fillet = json!({"body": "Collar", "edges": [[side * 9.0, 3.041381, -2]], "radius": "0.5 mm"});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        before - valid_volume(s, "Collar")
    };
    let chain = removed(1.0, true);
    let picked = removed(1.0, false);
    assert!(picked > 0.0 && chain > picked, "the chain took off {chain}, the picked edge alone {picked}");
    let mirror = removed(-1.0, true);
    assert!((chain - mirror).abs() < 1e-7, "{chain} vs the mirror image's {mirror}");
}
