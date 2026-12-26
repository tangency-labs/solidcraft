use super::*;

/// A regular pentagon of the apothem `apothem`, one side facing the first corner's bisector, drawn out `height`
/// with a draft of `draft` degrees, its uprights rounded `upright`; hollowed to walls of `wall` if given; the
/// outer top rim chamfered `chamfer`. Then `last` on the edge between that chamfer and the wall.
///
/// Gives what `last` takes off, the length of the rim it runs along, rounded corners and all, and the turn
/// between the wall and the chamfer, half of the wall's turn to the top.
fn taken_beside_the_chamfer(
    [apothem, height, draft, upright, chamfer]: [f64; 5],
    wall: Option<f64>,
    last: impl Fn([f64; 3]) -> (&'static str, serde_json::Value),
) -> (f64, f64, f64) {
    let half = std::f64::consts::PI / 5.0;
    let draft = draft.to_radians();
    // the corner `k` at the height `z`, and the middle of the first side there
    let at = |z: f64| apothem + z * draft.det_tan();
    let corner = |k: f64, z: f64| {
        let (r, a) = (at(z) / half.det_cos(), half * 2.0f64.mul_add(k, 1.0));
        [r * a.det_cos(), r * a.det_sin(), z]
    };
    let side = |z: f64| [at(z) * (2.0 * half).det_cos(), at(z) * (2.0 * half).det_sin(), z];
    let ks = [0.0, 1.0, 2.0, 3.0, 4.0];
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let points: Vec<_> = ks.iter().map(|&k| corner(k, 0.0)[..2].to_vec()).collect();
    run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let taper = draft.to_degrees();
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": height, "taper": taper, "operation": "new"}));
    let uprights: Vec<_> = ks.iter().map(|&k| corner(k, height / 2.0)).collect();
    run(&mut s, "solid.fillet", json!({"edges": uprights, "radius": upright}));
    if let Some(wall) = wall {
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, height]], "thickness": wall}));
    }
    run(&mut s, "solid.chamfer", json!({"edges": [side(height)], "distance": chamfer}));
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let before = volume(&mut s);
    let z = height - chamfer * draft.det_cos();
    let (command, params) = last(side(z));
    run(&mut s, command, params);
    let took = before - volume(&mut s);
    let along = 10.0 * at(z) * half.det_tan() - upright * (10.0 * half.det_tan() - 2.0 * std::f64::consts::PI);
    (took, along, (std::f64::consts::FRAC_PI_2 + draft) / 2.0)
}

/// A second chamfer, of 0.34, on the edge the first left on a drafted tray's wall. Its first try is refused with
/// a trace left short of its end, and its second needs every retry (#38700): kept short like the one for a
/// trace that only ran on, it was refused.
///
/// Two legs of `d` that turn by `t` cut off a triangle of `d² sin(t) / 2` along the rim, within 1 % for its
/// centroid lying inside the rim.
#[test]
fn a_second_chamfer_beside_the_first_on_a_drafted_tray_builds() {
    let d = 0.34;
    let (took, along, turn) = taken_beside_the_chamfer([23.6864, 7.1017, 0.5, 6.4557, 1.3124], Some(2.8954), |edge| {
        ("solid.chamfer", json!({"edges": [edge], "distance": d}))
    });
    let want = d * d * turn.det_sin() / 2.0 * along;
    assert!(rel(took, want) < 0.01, "{took} against {want}");
}

/// A curvature-continuous round of 0.0934 on such an edge of a drafted prism. Its first try fails at the edges of
/// a corner, not as a solid left open, and its second try builds it (#38700).
///
/// Such a round takes off what the circular one does, `r² (tan(t / 2) - t / 2)` along the rim, within 2 % for its
/// centroid lying inside the rim and its own section.
#[test]
fn a_curvature_round_beside_a_chamfer_on_a_drafted_prism_builds() {
    let r = 0.0934;
    let (took, along, turn) = taken_beside_the_chamfer([24.1043, 5.2296, 0.25, 6.5519, 0.5288], None, |edge| {
        ("solid.fillet", json!({"edges": [edge], "type": "curvature", "radius": r}))
    });
    let want = r * r * ((turn / 2.0).det_tan() - turn / 2.0) * along;
    assert!(rel(took, want) < 0.02, "{took} against {want}");
}
