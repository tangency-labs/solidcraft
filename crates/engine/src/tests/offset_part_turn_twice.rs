//! The end of a part-turn revolve moved again (tangency-labs/solidcraft#38089): its round wall only
//! gets shorter, and the move was refused.

use super::*;
use solidcraft_derive::json;

/// The volume below `top` of an arc's wall revolved by `turn` degrees, solid to the axis, the arc from
/// `(r0, 0)` through `(rm, -h / 2)` to `(r1, -h)`: half the turn times the integral of the radius squared.
fn below(arc: [f64; 4], turn: f64, top: f64) -> f64 {
    let [r0, rm, r1, h] = arc;
    // the circle through the three points: its centre's depth and radius from the two chords
    let (ax, ay, bx, by) = (rm - r0, h / 2.0, r1 - r0, h);
    let d = 2.0 * (ax * by - ay * bx);
    let (a, b) = (ax * ax + ay * ay, bx * bx + by * by);
    let (cx, cy) = ((by * a - ay * b) / d, (ax * b - bx * a) / d);
    let (radius2, side) = (cx * cx + cy * cy, (ax - cx).signum());
    let square = |depth: f64| {
        let r = r0 + cx + side * (radius2 - (depth - cy) * (depth - cy)).sqrt();
        r * r
    };
    // Simpson's rule
    let n = 2000;
    let step = (h - top) / f64::from(n);
    let sum: f64 = (0..=n).map(|i| square(top + step * f64::from(i)) * if i == 0 || i == n { 1.0 } else { 2.0 + 2.0 * f64::from(i % 2) }).sum();
    turn * std::f64::consts::PI / 360.0 * sum * step / 3.0
}

fn revolved(arc: [f64; 4], turn: f64) -> Session {
    let [r0, rm, r1, h] = arc;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [r0, 0], "through": [rm, -h / 2.0], "end": [r1, -h]}));
    for line in [[[r1, -h], [0.0, -h]], [[0.0, -h], [0.0, 0.0]], [[0.0, 0.0], [r0, 0.0]]] {
        run(&mut s, "sketch.line", json!({"points": line}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
    s
}

/// Waisted and bulging walls, one, two and three moves in, with both commands, against the integral.
#[test]
fn the_end_of_a_part_turn_moves_in_again() {
    let parts: [([f64; 4], f64, &[f64]); 3] = [
        ([5.840_798_454, 5.030_323_744, 5.207_719_546, 9.703_130_528], 150.232, &[0.361_369, 0.203_067]),
        ([10.093_459_6, 9.944_111_271, 8.752_384_146, 12.876_024_164], 135.655, &[0.437_996, 0.022_075]),
        ([8.0, 6.5, 8.0, 10.0], 90.0, &[0.3, 0.2, 0.4]),
    ];
    for (arc, turn, moves) in parts {
        for command in ["solid.offset_face", "solid.transform_face"] {
            let mut s = revolved(arc, turn);
            let mut top = 0.0;
            for d in moves {
                let half = turn * std::f64::consts::PI / 360.0;
                let at = json!([3.0 * cad_geom::det::cos(half), 3.0 * cad_geom::det::sin(half), top]);
                let params =
                    if command == "solid.offset_face" { json!({"faces": [at], "distance": -d}) } else { json!({"face": at, "translate": [0, 0, d]}) };
                run(&mut s, command, params);
                top += d;
                let volume = volume(&mut s);
                let want = below(arc, turn, top);
                assert!((volume - want).abs() < 1e-7 * want, "{command} {turn} at {top}: {volume} against {want}");
            }
        }
    }
}

/// A bulging wall that leans over the moved end keeps its lip, in two moves as in one.
#[test]
fn two_moves_in_under_a_leaning_wall_are_one() {
    let turn = 150.39_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let made = |steps: &[f64]| {
        let mut s = revolved([18.1206, 21.6936, 19.0612, 5.6737], turn);
        let mut top = 0.0;
        for d in steps {
            let at = json!([5.0 * cad_geom::det::cos(half), 5.0 * cad_geom::det::sin(half), top]);
            run(&mut s, "solid.transform_face", json!({"face": at, "translate": [0, 0, d]}));
            top += d;
        }
        volume(&mut s)
    };
    let (one, two) = (made(&[0.7312]), made(&[0.4988, 0.2324]));
    assert!((one - 3035.2838).abs() < 1e-3, "{one}");
    assert!((two - one).abs() < 1e-7 * one, "{two} against {one}");
}

/// Moved out, the waisted wall goes on round its tube, but the bulging one inside would run on
/// straight (its circle's centre lies past the axis, so it is no torus): refused, not built short.
#[test]
fn a_second_move_out_beside_a_wall_that_would_run_on_straight_is_refused() {
    let turn = 160.437_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [14.871508854, 0], "through": [12.556460537, -3.656963712], "end": [13.033189891, -7.313927423]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[13.033189891, -7.313927423], [6.326372549, -7.313927423]]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [7.057904713, 0], "through": [6.919864985, -3.656963712], "end": [6.326372549, -7.313927423]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[7.057904713, 0], [14.871508854, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
    let at = |z: f64| json!([11.0 * cad_geom::det::cos(half), 11.0 * cad_geom::det::sin(half), z]);
    run(&mut s, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, -0.376814]}));
    let again = s.execute("solid.transform_face", &json!({"face": at(-0.376814), "translate": [0, 0, -0.11233]})).unwrap_err().to_string();
    assert!(again.contains("one move in place of several"), "{again}");
}

/// A wall that leans over the moved end by a little: the plane meets its circle twice, close together,
/// and the farther one would cut the lip off (2267.787, 4365.934 and 629.006). Two moves keep the lip,
/// as one move does, or the second is refused.
#[test]
fn a_second_move_never_cuts_a_small_lip_off() {
    let parts = [
        ([11.16, 15.879, 10.623, 7.681], 219.17_f64, [0.5346, 2.1384], 2959.276),
        ([18.78, 22.735, 18.612, 6.359], 242.42, [0.4402, 1.7608], 5220.967),
        ([15.186, 16.825, 15.288, 3.146], 126.89, [0.2152, 0.8608], 708.528),
    ];
    for (arc, turn, moves, want) in parts {
        let half = turn * std::f64::consts::PI / 360.0;
        let at = |z: f64| json!([3.0 * cad_geom::det::cos(half), 3.0 * cad_geom::det::sin(half), z]);
        let mut one = revolved(arc, turn);
        run(&mut one, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, moves[0] + moves[1]]}));
        let kept = volume(&mut one);
        assert!((kept - want).abs() < 1e-2, "{turn}: {kept}");
        let mut two = revolved(arc, turn);
        run(&mut two, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, moves[0]]}));
        match two.execute("solid.transform_face", &json!({"face": at(moves[0]), "translate": [0, 0, moves[1]]})) {
            Ok(_) => {
                let volume = volume(&mut two);
                assert!((volume - kept).abs() < 1e-7 * kept, "{turn}: {volume} against {kept}");
            }
            Err(e) => assert!(e.to_string().contains("one move in place of several"), "{e}"),
        }
    }
}

/// The same with the wall moved after the end: the end's plane meets the wall's circle, now 0.3 mm
/// wider, on both sides of the lip. The lip stays, or the move is refused. The volume is half the turn
/// times the integral of the radius squared round that circle from the bottom to the end, both on the
/// inside of their lips; cut off at the far side of the upper one it would be 3394.925.
#[test]
fn a_leaning_wall_moved_after_the_end_keeps_its_lip() {
    let turn = 219.17_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let at = |r: f64, z: f64| json!([r * cad_geom::det::cos(half), r * cad_geom::det::sin(half), z]);
    let mut s = revolved([11.16, 15.879, 10.623, 7.681], turn);
    run(&mut s, "solid.transform_face", json!({"face": at(3.0, 0.0), "translate": [0, 0, 0.5346]}));
    match s.execute("solid.offset_face", &json!({"faces": [at(15.879, 3.8405)], "distance": 0.3})) {
        Ok(_) => {
            let volume = volume(&mut s);
            assert!((volume - 3542.5896).abs() < 1e-2, "{volume}");
        }
        Err(e) => assert!(e.to_string().contains("one move in place of several"), "{e}"),
    }
}

/// The same with the end, the wall and the bottom moved in together by 3 mm after the end: the wall's
/// circle, now of radius 0.98, still stands past both flat ends. The lips stay, or the move is
/// refused; with the upper one cut off it would be 366.93.
#[test]
fn a_leaning_wall_moved_with_its_ends_keeps_its_lips() {
    let turn = 219.17_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let at = |r: f64, z: f64| json!([r * cad_geom::det::cos(half), r * cad_geom::det::sin(half), z]);
    let mut s = revolved([11.16, 15.879, 10.623, 7.681], turn);
    run(&mut s, "solid.transform_face", json!({"face": at(3.0, 0.0), "translate": [0, 0, 0.5346]}));
    let faces = [at(3.0, 0.5346), at(15.879, 3.8405), at(3.0, 7.681)];
    match s.execute("solid.offset_face", &json!({"faces": faces, "distance": -3})) {
        Ok(_) => {
            let volume = volume(&mut s);
            assert!((volume - 402.89).abs() < 1e-2, "{volume}");
        }
        Err(e) => assert!(e.to_string().contains("one move in place of several"), "{e}"),
    }
}

/// A spline wall, no torus, that rises 0.22 mm past the end it leans over: the wall moved, or the end
/// moved under it. The end's plane meets it on both sides of the lip. The lip stays, or the move is
/// refused. The volumes are half the turn times the integral of the radius squared along the spline's
/// normal offset, run on straight at its ends, from the inside of the lip; from the far side they
/// would be 2838.217, 2716.724, 2667.784, 2733.597, 2540.313 and 2374.977.
#[test]
fn a_leaning_spline_wall_keeps_its_lip() {
    let turn = 219.17_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let at = |r: f64, z: f64| json!([r * cad_geom::det::cos(half), r * cad_geom::det::sin(half), z]);
    let moves = [
        ("wall", 0.3, 2890.807),
        ("wall", 0.05, 2735.620),
        ("wall", -0.05, 2677.128),
        ("end", -0.15, 2736.145),
        ("end", 0.5, 2622.668),
        ("end", 1.0, 2561.322),
    ];
    for (moved, d, want) in moves {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": [[10, 0], [14, 1.5], [16, -5], [11, -8]], "connect": false}));
        for line in [[[11, -8], [0, -8]], [[0, -8], [0, 0]], [[0, 0], [10, 0]]] {
            run(&mut s, "sketch.line", json!({"points": line}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
        let done = if moved == "wall" {
            s.execute("solid.offset_face", &json!({"faces": [at(13.875, 2.3125)], "distance": d}))
        } else {
            s.execute("solid.transform_face", &json!({"face": at(3.0, 0.0), "translate": [0, 0, d]}))
        };
        match done {
            Ok(_) => {
                let volume = volume(&mut s);
                assert!((volume - want).abs() < 1e-2, "{moved} {d}: {volume} against {want}");
            }
            Err(e) => assert!(e.to_string().contains("one move in place of several"), "{moved} {d}: {e}"),
        }
    }
}
