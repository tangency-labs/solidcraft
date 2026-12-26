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
