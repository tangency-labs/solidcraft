//! `parts.insert` with `at`: a countersunk screw picked anywhere on a countersink (its outer rim,
//! its cone or the edge where it meets the bore) is seated on the hole's axis with its head in the
//! countersink. A pick on the outer rim was taken as a flat face (the screw stood on the face at
//! the picked point) and a pick on the cone seated the head on the outer rim (standing out of the
//! countersink by the head's height).

use serde_json::{Value, json};
use solidcraft_geom::MeshGeom;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The world bounds `(min, max)` of the bodies of the component named `name`.
fn bounds(s: &Session, name: &str) -> ([f64; 3], [f64; 3]) {
    let world = s.world_state().unwrap();
    let comp = s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for b in world.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
        let bb = b.mesh().bounds();
        for (i, (min, max)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
            lo[i] = lo[i].min(min);
            hi[i] = hi[i].max(max);
        }
    }
    (lo, hi)
}

/// A 100 x 40 x 10 plate (top face z = 10, moved by `dy` along y) with an M8 clearance hole at
/// (50, 20 + dy) countersunk for an ISO 10642 head: the countersink's outer rim has radius 9.46 at
/// z = 10 and meets the 9 mm bore at z = 5.04. With `in_component`, the plate is a component placed
/// twice, the second time `dy` along y, and the holes are picked on that second placement.
fn plate(in_component: bool, dy: f64) -> Session {
    let mut s = crate::session();
    let comp = in_component.then(|| run(&mut s, "component.create", json!({"name": "Plate", "grounded": true}))["component"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [50, 20, 10], "clearance": "M8", "head": "ISO 10642"}));
    if let Some(comp) = comp {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, dy, 0]}));
    }
    s
}

/// Inserts an M8 x 30 countersunk screw at `at` and returns its bounds.
fn insert(s: &mut Session, at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let r = run(s, "parts.insert", json!({"family": "countersunk_socket_screw", "size": "M8", "length": 30, "at": at, "name": "Screw"}));
    assert!(r["joint"].as_u64().is_some(), "{r}");
    bounds(s, "Screw")
}

fn check(in_component: bool, dy: f64) {
    // The edge where the countersink meets the bore was already seated right: the head's top
    // 0.5 mm under the face (its cone on the countersink's), the 30 mm length below it.
    let picks = [
        ("inner edge", [50.0, 24.5 + dy, 5.04]),
        ("outer rim", [50.0, 29.46 + dy, 10.0]),
        ("just inside the outer rim", [59.4, 20.0 + dy, 10.0]),
        ("cone", [50.0, 27.0 + dy, 7.54]),
    ];
    for (what, at) in picks {
        let mut s = plate(in_component, dy);
        let (lo, hi) = insert(&mut s, at);
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        assert!((centre[0] - 50.0).abs() < 0.05 && (centre[1] - 20.0 - dy).abs() < 0.05, "{what}: on the hole's axis: {lo:?} {hi:?}");
        assert!((hi[2] - 9.5).abs() < 0.02 && (lo[2] + 20.5).abs() < 0.02, "{what}: head in the countersink: {lo:?} {hi:?}");
    }
}

#[test]
fn a_countersunk_screw_picked_on_its_countersink_seats_in_it() {
    check(false, 0.0);
}

#[test]
fn a_countersunk_screw_picked_on_a_placed_parts_countersink_seats_in_it() {
    check(true, 100.0);
}

/// A socket head cap screw picked on the cone (nearer its outer rim) keeps its earlier seat (on the
/// countersink's outer rim, on the hole's axis): only a countersunk head goes down into it.
#[test]
fn a_cap_screw_picked_on_a_countersink_keeps_its_seat() {
    let mut s = plate(false, 0.0);
    let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M8", "length": 30, "at": [50, 28, 8.54], "name": "Cap"}));
    assert!(r["joint"].as_u64().is_some(), "{r}");
    let (lo, hi) = bounds(&s, "Cap");
    assert!(((lo[0] + hi[0]) / 2.0 - 50.0).abs() < 0.05 && ((lo[1] + hi[1]) / 2.0 - 20.0).abs() < 0.05, "{lo:?} {hi:?}");
    assert!((lo[2] + 20.0).abs() < 0.02 && (hi[2] - 18.0).abs() < 0.02, "{lo:?} {hi:?}");
}
