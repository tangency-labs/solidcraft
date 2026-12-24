use super::*;

/// A bar 16 wide along x, its top flat to y = 0.79 and bent up from there, its +x end cut off
/// `lean` from square, the end's top edge rounded 2, and its straight top edge at y = -8 chamfered
/// 0.4 on round the end; shelled to a wall of `wall`, open at the bottom.
fn shelled(lean: f64, wall: f64) -> std::result::Result<f64, String> {
    let mut s = Session::default();
    let side = json!({"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": side, "name": "S0"}));
    run(&mut s, "sketch.line", json!({"points": [[-8, 8], [0.7925, 8]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0.7925, 8], [5.271, 8], [8, 11]], "degree": 2}));
    run(&mut s, "sketch.line", json!({"points": [[8, 11], [8, 0], [-8, 0], [-8, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 40, "operation": "new", "body_name": "B"}));
    let t = lean.to_radians().det_tan();
    let past = json!([[-30.0 * t, -30], [60, -30], [60, 30], [30.0 * t, 30], [-30.0 * t, -30]]);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"}));
    run(&mut s, "sketch.line", json!({"points": past}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[-3.644875 * t, -3.644875, 8]], "radius": 2}));
    run(&mut s, "solid.chamfer", json!({"edges": [[-12, -8, 8]], "distance": 0.4, "tangent_chain": true}));
    match s.execute("solid.shell", &json!({"faces": [[-10, 0, 0]], "thickness": wall})) {
        Ok(_) => Ok(volume(&mut s)),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// #37182: the chamfer's edge turns by `lean` where the end's round begins, so in the inset the two
/// corners there lie `wall tan(lean) tan(22.5 deg)` apart along the top. Between about 0.0016 and
/// 0.003 the round's inset had one corner for both and the top's had two, and the shell was refused
/// ("a merged vertex needs tolerance"). At 1 degree that is a wall of 0.25 to 0.4.
///
/// The wall is what the outer faces sweep moving in by `wall`: by Steiner's formula a cubic in it,
/// 0 at 0, but for the little by which the chamfer's angle to the faces beside it changes along the
/// round. The cubic is taken through walls either side of that range, which built before.
#[test]
fn a_shell_beside_a_slight_turn_builds_at_every_wall() {
    let known = [0.1, 0.2, 0.5].map(|w| (w, shelled(1.0, w).unwrap()));
    for wall in [0.25, 0.3, 0.4] {
        let want: f64 = known
            .iter()
            .map(|&(w, v)| {
                let others = known.iter().filter(|k| k.0 != w);
                others.fold(v * wall / w, |v, k| v * (wall - k.0) / (w - k.0))
            })
            .sum();
        let got = shelled(1.0, wall).unwrap_or_else(|e| panic!("a wall of {wall}: {e}"));
        assert!(rel(got, want) < 3e-5, "a wall of {wall}: {got}, not {want}");
    }
    let (wall, want) = (0.1, shelled(2.5, 0.1).unwrap() + shelled(3.5, 0.1).unwrap());
    let got = shelled(3.0, wall).unwrap_or_else(|e| panic!("at 3 degrees: {e}"));
    assert!(rel(got, 0.5 * want) < 3e-5, "at 3 degrees: {got}, not {}", 0.5 * want);
}
