//! `surface.extend` up to a point or a vertex of the very body it extends (#34040).

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn area(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

/// One body of a C, lips of 20 and 40 on a back of 10, and a sheet facing the short lip in its plane, from
/// x = 22 to 40, all 20 high: 20 x (20 + 10 + 40 + 18) = 1760. The short lip up to the facing sheet's
/// near corner, or a point under it, closes the gap: 2 x 20 more, 1800, though the plane x = 22
/// crosses the long lip. Taken back, 1760 again.
#[test]
fn a_gap_closes_up_to_the_corner_of_the_sheet_facing_it() {
    for (form, up_to) in [("vertex", json!({"body": "S", "vertex": [22, 0, 20]})), ("point", json!({"point": [22, 0, 5]}))] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SS"}));
        run(&mut s, "sketch.line", json!({"points": [[20, 0], [0, 0], [0, 10], [40, 10]], "closed": false, "ids": ["a", "b", "c"]}));
        run(&mut s, "sketch.line", json!({"points": [[22, 0], [40, 0]], "closed": false, "ids": ["d"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "SS", "curves": ["a", "b", "c", "d"], "distance": 20, "body_name": "S"}));
        assert!((area(&s, "S") - 1760.0).abs() < 1e-6, "{form}: before: {}", area(&s, "S"));
        run(&mut s, "surface.extend", json!({"body": "S", "edges": [[20, 0, 10]], "up_to": up_to}));
        assert!((area(&s, "S") - 1800.0).abs() < 1e-6, "{form}: {}", area(&s, "S"));
        run(&mut s, "edit.undo", json!({}));
        assert!((area(&s, "S") - 1760.0).abs() < 1e-6, "{form}: undone: {}", area(&s, "S"));
    }
}
