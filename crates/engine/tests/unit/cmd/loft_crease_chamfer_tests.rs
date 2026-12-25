//! Chamfer of a crease of a loft from a rectangle to a circle, the loft standing on a plate
//! (tangency-labs/solidcraft#40878).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The volume of the design's bodies together, each a valid solid.
fn volume(s: &Session) -> f64 {
    let state = s.world_state().unwrap();
    let volumes = state.bodies.iter().map(|b| {
        let check = solidcraft_kernel::validity(&b.body);
        assert!(check.ok(), "{}: {check:?}", b.name);
        solidcraft_kernel::measure(&b.body).unwrap().volume
    });
    volumes.sum()
}

/// A 40 x 30 rectangle lofted to a circle of radius 6 at 35 above it, on a plate 6 high: joined
/// to the plate, or a body of its own.
fn loft(joined: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [30, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "6 mm"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 6]}, "name": "Bottom"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "41 mm", "name": "TopPlane"}));
    run(&mut s, "sketch.create", json!({"plane": "TopPlane", "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 6}));
    run(&mut s, "sketch.finish", json!({}));
    let operation = if joined { "join" } else { "new" };
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "operation": operation}));
    s
}

/// What a chamfer of `distance` on the crease through `(x, y)` at half the height takes away.
fn taken(joined: bool, x: f64, y: f64, distance: f64) -> f64 {
    let mut s = loft(joined);
    let before = volume(&s);
    run(&mut s, "solid.chamfer", json!({"distance": distance, "edges": [[x, y, 23.5]]}));
    before - volume(&s)
}

/// Each of the four creases builds on the plate, and takes away what it takes from the loft that
/// is a body of its own: the plate lies under the loft's foot, outside the chamfer.
#[test]
fn a_crease_on_a_plate_chamfers_as_on_the_loft_alone() {
    for distance in [0.1, 0.5] {
        let alone = taken(false, 12.4, -9.3, distance);
        assert!(alone > 0.0);
        for (x, y) in [(12.4, 9.3), (12.4, -9.3), (-12.4, 9.3), (-12.4, -9.3)] {
            let on_plate = taken(true, x, y, distance);
            assert!((on_plate - alone).abs() < 1e-6, "{distance} at ({x}, {y}): {on_plate} for {alone}");
        }
    }
}

/// A crease and the foot beside it, chamfered in one step, stay refused on the plate, and the body
/// stays as it was. Built, the foot's chamfer would be narrower than asked towards its ends, as one
/// offset is taken for all of an edge that shares a face with another of the step. This may build
/// once both keep their size.
#[test]
fn a_crease_and_its_foot_in_one_step_stay_refused_on_a_plate() {
    let mut s = loft(true);
    let before = volume(&s);
    let chamfer = json!({"distance": 0.4, "edges": [[12.4, -9.3, 23.5], [20, 0, 6]]});
    let refused = s.execute("solid.chamfer", &chamfer);
    assert!(refused.is_err(), "{refused:?}");
    assert!((volume(&s) - before).abs() < 1e-9);
}

/// `loft-crease-chamfer-refused-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: this
/// loft 11 high, where that version builds the 0.5 chamfer, then made 35 high, where it refuses
/// it. It opens as it was saved and says so; Undo takes the rebuilt one, with the chamfer.
#[test]
fn a_crease_chamfer_refused_by_0_72_0_builds_when_rebuilt() {
    let whole = volume(&loft(true));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-crease-chamfer-refused-0.72.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!((volume(&s) - whole).abs() < 1e-6, "as saved: {} for {whole}", volume(&s));
    assert!(said.contains("Body1 came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let want = whole - taken(false, 12.4, -9.3, 0.5);
    assert!((volume(&s) - want).abs() < 1e-6, "rebuilt: {} for {want}", volume(&s));
}
