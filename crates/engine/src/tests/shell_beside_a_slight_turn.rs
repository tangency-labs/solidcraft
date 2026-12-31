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

/// `shell-beside-a-turn-beyond-the-corners-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run
/// --save`): an imported STEP block 40 x 30 x 20 with a cubic corner 2.95 x 2.07 on each upright edge,
/// written on a spline that turns by 0.38 degrees where the corner ends (#41305), and a Shell open at the
/// top, its wall the parameter `wall`, set to 1 after the Shell. 0.73.0 refused that wall, so the block was
/// saved whole. It opens as saved; checked, it is shown shelled, since the block follows its STEP file, and
/// the note says that the Shell failed when the design was saved.
///
/// The wall takes from the profile, of area `a` and length `l`, all but its parallel 1 inside, of area
/// `a - l + pi` (Steiner's formula: the profile is convex and bends nowhere tighter than 1). A corner is
/// drawn here in 4,000 chords, which leaves less than 1e-7 of its area and length out.
#[test]
fn a_shell_0_73_0_refused_beside_a_turn_beyond_its_faces_builds_on_opening() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-beside-a-turn-beyond-the-corners-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (rx, ry) = (2.95, 2.07);
    let corner = |i: u32| {
        let t = f64::from(i) / 4000.0;
        let (q, r) = (1.0 - t, 3.0 * t * (1.0 - t));
        (rx * (0.4 * r * t + t * t * t), ry * (q * q * q + 0.4 * r * q))
    };
    let (mut off, mut long) = (0.0, 0.0);
    for i in 0..4000 {
        let ((x0, y0), (x1, y1)) = (corner(i), corner(i + 1));
        off += 0.5 * (x1 * y0 - x0 * y1);
        long += ((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0)).sqrt();
    }
    let (a, l) = (40.0 * 30.0 - 4.0 * off, 2.0 * (40.0 + 30.0) - 4.0 * (rx + ry) + 4.0 * long);
    let (whole, shelled) = (20.0 * a, 20.0 * a - 19.0 * (a - l + PI));
    assert!(rel(volume(&mut s), whole) < 1e-7, "as saved: {}, not {whole}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("block came out differently") && said.contains("Shell1 failed when this design was saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), shelled) < 1e-7, "shelled: {}, not {shelled}", volume(&mut s));
}
