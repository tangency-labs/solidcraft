//! Shells that are refused when each edge of the wall is asked at its far end whether the face
//! beside it runs on smoothly, and build when it is asked at the end being trimmed.

use super::*;

#[track_caller]
fn shelled(s: &mut Session, params: Value) -> f64 {
    s.execute("solid.shell", &params).unwrap_or_else(|e| panic!("{params}: {e:?}"));
    volume(s)
}

/// A lofted tube joined to a cylinder across its foot, open at the tube's other end. The wall of
/// 1.72 was refused and the thinner ones built. The volumes are SolidCraft 0.71.0's. A thin wall's
/// volume is the part's area times the wall, less a part that grows with its square: the volume per
/// wall falls by the same amount over each step of the wall.
#[test]
fn a_lofted_tube_on_a_cylinder_is_hollowed_open_at_its_end() {
    let mut s = Session::default();
    let up = [-0.6251475297590988, 0.0, 0.7805066085793871];
    let end = [182.68673364127008, 0.0, 146.32311757547697];
    for (name, origin, [w, h], radius) in [("A0", [0.0; 3], [17.36, 17.25], 10.69), ("A1", end, [14.5, 11.99], 3.8)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": [0, 1, 0], "y_dir": up}, "name": name}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-w, -h], "p1": [w, h], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "A0"}, {"sketch": "A1"}], "operation": "new", "body_name": "A"}));
    let foot = json!({"radius": 18.3, "height": 59.1, "base": [0, -29.55, 0], "axis": "Y", "operation": "new", "body_name": "Y"});
    run(&mut s, "solid.cylinder", foot);
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["Y"], "operation": "join"}));
    let per_wall = [(1.0, 30_827.572_146), (1.36, 41_439.080_298), (1.72, 51_794.694_292)].map(|(wall, want)| {
        let got = shelled(&mut s, json!({"faces": [end], "thickness": wall}));
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(got, want) < 1e-6, "wall {wall}: {got} against {want}");
        got / wall
    });
    let [thin, middle, thick] = per_wall;
    assert!(((thin - middle) - (middle - thick)).abs() < 0.01 * (thin - middle), "{per_wall:?}");
}
