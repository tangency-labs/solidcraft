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
    let base = plate(in_component, dy);
    let picks = [
        ("inner edge", [50.0, 24.5 + dy, 5.04]),
        ("outer rim", [50.0, 29.46 + dy, 10.0]),
        ("just inside the outer rim", [59.4, 20.0 + dy, 10.0]),
        ("cone", [50.0, 27.0 + dy, 7.54]),
    ];
    crate::run_parallel(picks.len(), |i| {
        let (what, at) = picks[i];
        let mut s = base.scratch();
        let (lo, hi) = insert(&mut s, at);
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        assert!((centre[0] - 50.0).abs() < 0.05 && (centre[1] - 20.0 - dy).abs() < 0.05, "{what}: on the hole's axis: {lo:?} {hi:?}");
        assert!((hi[2] - 9.5).abs() < 0.02 && (lo[2] + 20.5).abs() < 0.02, "{what}: head in the countersink: {lo:?} {hi:?}");
    });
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

/// A 60 x 30 x 20 plate with a through hole of Ø6.6 at (20, 15) that opens out at both ends, by a
/// 3 mm Chamfer or by a Ø12.6 x 90° countersink on top and on the far side. Either way each end has
/// a 45° cone from the bore's r = 3.3 to r = 3.3 + 3 = 6.3: from z = 17 up to the face at z = 20 on
/// top, from z = 3 down to the face at z = 0 underneath.
fn opened_plate(chamfer: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Plate"}));
    if chamfer {
        run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 6.6}));
        run(&mut s, "solid.chamfer", json!({"edges": [[23.3, 15, 20], [23.3, 15, 0]], "distance": 3}));
    } else {
        let far = json!({"type": "countersink", "cs_diameter": 12.6, "cs_angle": 90});
        run(
            &mut s,
            "solid.hole",
            json!({"position": [20, 15, 20], "diameter": 6.6, "type": "countersink", "cs_diameter": 12.6, "cs_angle": 90, "far": far}),
        );
    }
    s
}

/// An M6 cap screw (head Ø10 x 6, 16 long) or nut (5.2 thick, its flat face r = 10/√3 - 1.2 = 4.57)
/// is narrower than the cone's outer rim (r = 6.3), so it cannot rest on the face around it. A point
/// anywhere up the cone, at either end of the hole, seats it on that rim's centre, facing out of the
/// hole: on top a head from z = 20 to 26 with its shank down to 20 - 16 = 4, a nut from 20 to 25.2.
/// A point nearer the bore turned it over into the hole, and a point on the rim itself stood it on
/// the face beside the hole. The bore's own rim (0) is a pick on the bore's wall, as before: the
/// part stands on the cone's foot, z = 17 on top or z = 3 underneath.
#[test]
fn a_cap_screw_or_nut_picked_anywhere_on_a_cone_sits_on_its_outer_rim_facing_out() {
    // From the narrow rim (0) to the outer one (1), off the cone's seam: (0.6, 0.8) is a unit radial.
    let point = |top: bool, t: f64| {
        let r = 3.3 + 3.0 * t;
        [20.0 + 0.6 * r, 15.0 + 0.8 * r, if top { 17.0 + 3.0 * t } else { 3.0 - 3.0 * t }]
    };
    for chamfer in [true, false] {
        let base = opened_plate(chamfer);
        // How far each part reaches out of its seat, and into the hole.
        for (family, out, into) in [("socket_head_cap_screw", 6.0, 16.0), ("hex_nut", 5.2, 0.0)] {
            for (top, way, face, foot) in [(true, 1.0, 20.0, 17.0), (false, -1.0, 0.0, 3.0)] {
                for t in [0.0, 0.1, 0.3, 0.499, 0.5, 0.501, 0.7, 0.9, 1.0] {
                    let mut s = base.scratch();
                    let at = point(top, t);
                    let r = run(&mut s, "parts.insert", json!({"family": family, "size": "M6", "at": at, "name": "Part"}));
                    let (lo, hi) = bounds(&s, "Part");
                    let what = format!("{family} at {t} of the cone, top {top}, chamfer {chamfer}: {r} {lo:?} {hi:?}");
                    let z = r["directions"][0][2].as_f64().unwrap();
                    assert!((z - way).abs() < 1e-9, "faces out of the hole: {what}");
                    let seat = if t == 0.0 { foot } else { face };
                    let (low, high) = if top { (seat - into, seat + out) } else { (seat - out, seat + into) };
                    assert!(((lo[0] + hi[0]) / 2.0 - 20.0).abs() < 0.05 && ((lo[1] + hi[1]) / 2.0 - 15.0).abs() < 0.05, "on the axis: {what}");
                    assert!((lo[2] - low).abs() < 0.02 && (hi[2] - high).abs() < 0.02, "{what}");
                }
            }
        }
    }
}

/// One hole named twice in one `at` list, on a cone and on the bore's wall at that end, takes one
/// part either way round: the seat on the cone's outer rim holds the cone's own stretch of the
/// axis, which meets the bore's. The cones at the two ends of the hole, with the bore between them,
/// take one part each.
#[test]
fn a_hole_named_on_its_cone_and_on_its_bore_takes_one_part_and_each_end_its_own() {
    // Halfway up each cone (r = 4.8), and on the bore (r = 3.3) at z = 12 and z = 5, off the seams.
    let (top, bottom) = ([22.88, 18.84, 18.5], [22.88, 18.84, 1.5]);
    let (bore_high, bore_low) = ([21.98, 17.64, 12.0], [21.98, 17.64, 5.0]);
    for chamfer in [true, false] {
        let base = opened_plate(chamfer);
        for (at, parts) in [(vec![top, bore_high], 1), (vec![bore_high, top], 1), (vec![bottom, bore_low], 1), (vec![top, bottom], 2)] {
            let mut s = base.scratch();
            let r = run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "at": at, "name": "Nut"}));
            let placed = r["occurrences"].as_array().map_or(0, Vec::len);
            assert_eq!(placed, parts, "{at:?}, chamfer {chamfer}: {r}");
        }
    }
}
