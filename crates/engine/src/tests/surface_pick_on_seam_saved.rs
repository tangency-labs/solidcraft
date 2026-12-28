//! A rim picked at the point where a cone's, a ball's or a turned body's seam meets it is the rim, for
//! Ruled Surface, Surface Patch and Surface Extend (#41013), also in designs saved with such a pick.
use super::*;
use std::f64::consts::PI;

/// The top rim of the saved cones: its radius, and the ruled strip's height along the cone's axis.
const R: f64 = 6.883555;
const HIGH: f64 = 4.56;

fn area(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name} in {m}"));
    body["area_mm2"].as_f64().unwrap()
}

#[track_caller]
fn has(s: &mut Session, when: &str, name: &str, want: f64) {
    let got = area(s, name);
    assert!(rel(got, want) < 1e-6, "{when}: {name} is {got}, not {want}");
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn no_errors(s: &Session) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Saved by SolidCraft 0.72.0: a cone with a ruled strip (`2 pi R HIGH`) and a patch (`pi R^2`) on its top
/// rim, both picked at (R, 0, 20.722), where the seam meets the rim. They rebuild as they were saved.
#[test]
fn a_rim_picked_at_the_seam_in_0_72_0_rebuilds_as_saved() {
    let mut s = open("cone-rim-picked-at-seam-0.72.0.sc");
    has(&mut s, "shown as saved", "Ring", 2.0 * PI * R * HIGH);
    has(&mut s, "shown as saved", "Lid", PI * R * R);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    no_errors(&s);
    // Still so once another step is added.
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body", "body_name": "Box"}));
    no_errors(&s);
    has(&mut s, "after an edit", "Ring", 2.0 * PI * R * HIGH);
    has(&mut s, "after an edit", "Lid", PI * R * R);
}

/// Saved by SolidCraft 0.73.0, which took the seam: the strip runs up the cone's side, 99.452 mm^2. The
/// design opens with that strip and says it came out differently; rebuilt, it is the ring round the rim.
#[test]
fn a_strip_0_73_0_put_on_the_seam_opens_as_saved_and_rebuilds_on_the_rim() {
    let mut s = open("cone-rim-picked-at-seam-0.73.0.sc");
    has(&mut s, "shown as saved", "Ring", 99.45201497318739);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ring came out differently"), "{said}");
    has(&mut s, "kept as saved", "Ring", 99.45201497318739);
    run(&mut s, "edit.undo", json!({}));
    no_errors(&s);
    has(&mut s, "rebuilt", "Ring", 2.0 * PI * R * HIGH);
}

/// A new pick at the seam, on a ball cut flat at z = 8 (its rim's radius is 6) and on a turned body whose
/// top rim has radius 7: the strip `h` high along the axis is `2 pi r h`, the patch `pi r^2`. A turned skirt
/// extended there by 2 along its slope grows past radius 36: its cone's slant is `L = sqrt(4^2 +
/// 10^2)`, the new rim's radius `36 - 4 * 2 / L`, and the area `pi (40 + r) (L + 2)`.
#[test]
fn a_rim_picked_at_the_seam_of_a_ball_or_a_turned_body_is_the_rim() {
    let mut s = Session::default();
    let up = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10, "operation": "new_body", "body_name": "Ball"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 8], "length": 40, "width": 40, "height": 20, "operation": "cut", "targets": ["Ball"]}));
    run(&mut s, "sketch.create", json!({"plane": up.clone(), "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [8, 20], [12, 29], [5, 40], [7, 44], [0, 44], [0, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "V", "axis": axis.clone(), "angle": 360, "operation": "new_body", "body_name": "Vase"}));
    // The ball's rim is in two halves, from the seam's end round to the far side, so the middle of
    // each is picked too: the seam in place of one of them would branch.
    for (body, r, z, edges) in [("Ball", 6.0, 8.0, json!([[6, 0, 8], [0, 6, 8], [0, -6, 8]])), ("Vase", 7.0, 44.0, json!([[7, 0, 44]]))] {
        let (ring, lid) = (format!("{body} ring"), format!("{body} lid"));
        run(&mut s, "surface.ruled", json!({"body": body, "edges": edges.clone(), "distance": 3, "face": [0.3 * r, 0, z], "body_name": ring}));
        run(&mut s, "surface.patch", json!({"body": body, "edges": edges, "body_name": lid}));
        has(&mut s, "new", &ring, 2.0 * PI * r * 3.0);
        has(&mut s, "new", &lid, PI * r * r);
    }
    run(&mut s, "sketch.create", json!({"plane": up, "name": "K"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [36, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "K", "curves": ["l1"], "axis": axis, "angle": 360, "body_name": "Skirt"}));
    run(&mut s, "surface.extend", json!({"body": "Skirt", "edges": [[36, 0, 10]], "distance": 2}));
    let slant = 116.0_f64.sqrt();
    has(&mut s, "new", "Skirt", PI * (40.0 + 36.0 - 8.0 / slant) * (slant + 2.0));
}

/// The side of an extruded drop is one face that meets itself at a sharp upright edge, 12 high. Picked at
/// either end, that edge is taken as at its middle: the strip on it is `12 * 1.5` (#41088).
#[test]
fn a_drops_sharp_edge_picked_at_its_end_is_that_edge() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, -8], [22, 0], [10, 9], [0, 0]], "degree": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "D", "profiles": "all", "distance": 12, "operation": "new", "body_name": "Drop"}));
    for (name, z) in [("Middle", 6), ("Bottom", 0), ("Top", 12)] {
        run(&mut s, "surface.ruled", json!({"body": "Drop", "edges": [[0, 0, z]], "distance": 1.5, "mode": "normal", "body_name": name}));
        has(&mut s, "new", name, 12.0 * 1.5);
    }
}

/// Where several edges of a body meet, a path picked for a pipe is the edge 0.73.0 takes, not one the
/// rims' rule above prefers. A pipe of 0.4 across holds `pi 0.2^2` times its path's length. The coil's long
/// edge, a seam that goes round 3 times at radius 22 and rises 8 a turn, is taken at both ends; at
/// (18, 0, 0) the end circle of radius 2 is. A box's corners have edges of these lengths.
///
/// Test change: main wants one certain edge at three corners of the loft (20, 30 and 12 long), the first in
/// solidcore's order. That order hangs on rounding: with the foot 20.2 wide for 20, 0.75.0 starts at another side.
/// scx keeps an order of its own (decision 213). So the loft's edges are picked at their middles, where only one
/// is: `2 * 10`, `2 * 15`, `2 * 6` and the upright's `sqrt(4^2 + 7^2 + 25^2)`. A pick at a corner takes one of the
/// three edges that end there.
#[test]
fn a_path_picked_where_edges_meet_is_the_edge_0_73_0_takes() {
    let of = |length: f64| PI * 0.04 * length;
    let round = 2.0 * PI * 22.0;
    let along = 3.0 * (round * round + 64.0).sqrt();
    let coil = json!({"diameter": 40, "section_size": 4, "revolutions": 3, "pitch": 8, "body_name": "Body"});
    let mut spring = Session::default();
    run(&mut spring, "solid.coil", coil);
    let mut block = Session::default();
    run(&mut block, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 30, "height": 40, "operation": "new", "body_name": "Body"}));
    let upright = (16.0_f64 + 49.0 + 625.0).sqrt();
    let mut loft = Session::default();
    for (name, z, x, y) in [("S1", 0, 10, 15), ("S2", 25, 6, 8)] {
        run(&mut loft, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut loft, "sketch.line", json!({"points": [[-x, -y], [x, -y], [x, y], [-x, y]], "closed": true}));
        run(&mut loft, "sketch.finish", json!({}));
    }
    run(&mut loft, "solid.loft", json!({"sections": [{"sketch": "S1"}, {"sketch": "S2"}], "operation": "new", "body_name": "Body"}));
    let cases = [
        (&spring, json!([22, 0, 0]), along),
        (&spring, json!([22, 0, 24]), along),
        (&spring, json!([18, 0, 0]), 4.0 * PI),
        (&block, json!([0, 0, 0]), 30.0),
        (&block, json!([20, 30, 0]), 40.0),
        (&block, json!([20, 0, 40]), 20.0),
        (&loft, json!([0, 15, 0]), 20.0),
        (&loft, json!([10, 0, 0]), 30.0),
        (&loft, json!([0, 8, 25]), 12.0),
        (&loft, json!([8, 11.5, 12.5]), upright),
    ];
    let piped = |on: &Session, pick: &serde_json::Value| {
        let mut s = Session::opened((*on.doc).clone(), None);
        let pipe = json!({"path_body": "Body", "path_edges": [pick], "diameter": 0.4, "operation": "new_body", "body_name": "Pipe"});
        run(&mut s, "solid.pipe", pipe);
        solidcraft_kernel::measure(&s.model.state().body("Pipe").unwrap().body).unwrap().volume
    };
    for (on, pick, length) in cases {
        let got = piped(on, &pick);
        assert!(rel(got, of(length)) < 1e-4, "{pick}: {got}, not {}", of(length));
    }
    for (pick, meet) in
        [(json!([10, 15, 0]), [20.0, 30.0, upright]), (json!([10, -15, 0]), [20.0, 30.0, upright]), (json!([6, 8, 25]), [12.0, 16.0, upright])]
    {
        let got = piped(&loft, &pick);
        assert!(meet.iter().any(|l| rel(got, of(*l)) < 1e-4), "{pick}: {got} is none of the edges that meet there");
    }
}
