//! #43497: the end ring of a thickened part-turned circle is flat at every angle.

use crate::Session;
use solidcraft_derive::json;

#[cfg(feature = "solidcore")]
#[test]
fn a_bent_tube_end_takes_a_sketch_at_sixty_degrees() {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
        ("sketch.line", json!({"points": [[-60, 0], [60, 0]], "construction": true})),
        ("sketch.circle.center", json!({"center": [10, 40], "radius": 5})),
        ("sketch.finish", json!({})),
        ("surface.revolve", json!({"sketch": "Profile", "curves": ["c1"], "axis": "l1", "angle": "60 deg", "body_name": "Tube"})),
        ("surface.thicken", json!({"bodies": ["Tube"], "thickness": 1.5, "operation": "new_body", "body_name": "Wall"})),
        ("sketch.create", json!({"plane": {"face": [15.75, 20, 34.641016]}, "name": "OnEnd"})),
    ] {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
}
