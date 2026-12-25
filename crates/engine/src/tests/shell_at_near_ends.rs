//! Shells that are refused when each edge of the wall is asked at its far end whether the face
//! beside it runs on smoothly, and build when it is asked at the end being trimmed (#39058).

use super::*;

#[track_caller]
fn shelled(s: &mut Session, params: Value) -> f64 {
    s.execute("solid.shell", &params).unwrap_or_else(|e| panic!("{params}: {e:?}"));
    volume(s)
}

/// #39058: a three-sided prism, the edge at its sharp corner rounded from 4.3025 to 7.8807, open at
/// the round. The volume is the prism's less its hollow's: the triangle in by the wall, less its
/// corner beyond the walls' square ends, plus what the round and its two rails enclose (the integral
/// is with `a_prism_shelled_open_at_its_variable_round_is_right_or_refused_from_either_end` in
/// solidcore-ops). With the two radii exchanged it built before, to the same volume.
#[test]
fn a_prism_open_at_a_round_that_grows_builds_as_the_one_that_shrinks() {
    for (from, to, z) in [(4.3025, 7.8807, 10.10634316461161), (7.8807, 4.3025, 12.0 - 10.10634316461161)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let corners = json!([[0, 0], [60.0, 0], [52.66311796125398, 28.75058271755632]]);
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 12.0, "operation": "new", "body_name": "A"}));
        let round = json!({"edges": [[0, 0, 6.0]], "type": "variable", "start": [0, 0, 0], "radius": from, "radius2": to, "body": "A"});
        run(&mut s, "solid.fillet", round);
        let at = [20.58068476460313, 2.997141789009814, z];
        let got = shelled(&mut s, json!({"body": "A", "faces": [at], "thickness": 2.5591}));
        assert!((got - 5650.3341).abs() < 1e-3, "{from} to {to}: {got}");
    }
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
