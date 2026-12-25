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

/// Whether a move under a lip is refused or keeps the part's right volume `want`: what is wrong, if
/// not. Says which of the two it was (`--nocapture`), as a refusal passes too.
fn built_or_refused(s: &mut Session, case: &str, done: std::result::Result<Value, impl std::fmt::Display>, want: f64) -> Option<String> {
    match done {
        Ok(_) => {
            let volume = volume(s);
            println!("case: {case}: built, {volume} against {want}");
            ((volume - want).abs() >= 1e-2_f64.min(1e-4 * want)).then(|| format!("{case}: {volume} against {want}"))
        }
        Err(e) => {
            println!("case: {case}: refused");
            let e = e.to_string();
            (!e.contains("one move in place of several")).then(|| format!("{case}: {e}"))
        }
    }
}

/// The bulging part of 219.17 degrees with its end moved in, then its leaning wall moved out 0.3, or the
/// end, the wall and the bottom moved in together by 3. The end's plane meets the wall's circle on
/// both sides of the lip. The lip stays, or the move is refused. The volumes are half the turn times
/// the integral of the radius squared round the moved circle, from the inside of the lips; from the
/// far side of the upper one they would be 3394.925 and 366.929.
#[test]
fn a_leaning_wall_moved_after_the_end_keeps_its_lip() {
    let turn = 219.17_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let at = |r: f64, z: f64| json!([r * cad_geom::det::cos(half), r * cad_geom::det::sin(half), z]);
    let (end, wall, bottom) = (at(3.0, 0.5346), at(15.879, 3.8405), at(3.0, 7.681));
    let moves = [("the wall alone", json!([wall]), 0.3, 3542.590), ("with both ends", json!([end, wall, bottom]), -3.0, 402.890)];
    let mut wrong = Vec::new();
    for (case, faces, distance, want) in moves {
        let mut s = revolved([11.16, 15.879, 10.623, 7.681], turn);
        run(&mut s, "solid.transform_face", json!({"face": at(3.0, 0.0), "translate": [0, 0, 0.5346]}));
        let done = s.execute("solid.offset_face", &json!({"faces": faces, "distance": distance}));
        wrong.extend(built_or_refused(&mut s, case, done, want));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Spline walls, no tori, that the end's plane can meet more than once, and the wall moved, or the end
/// moved beside it. The first rises 0.22 mm past the end it leans over; the second falls 0.016 mm from
/// the end's edge and rises again to a crest 1.27 mm past it. The lip or crest stays, or the move is
/// refused. The volumes are half the turn times the integral of the radius squared along the spline's
/// normal offset, run on straight at its ends, from the crossing on the edge's side; from the next one
/// they would be 2838.217, 2716.724, 2667.784, 2733.597, 2540.313, 2374.977 and 4652.755.
#[test]
fn a_spline_wall_the_end_meets_twice_keeps_its_lip() {
    let turn = 219.17_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let at = |r: f64, z: f64| json!([r * cad_geom::det::cos(half), r * cad_geom::det::sin(half), z]);
    let part = |points: [[f64; 2]; 4]| {
        let [start, _, _, end] = points;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": points, "connect": false}));
        for line in [[end, [0.0, end[1]]], [[0.0, end[1]], [0.0, 0.0]], [[0.0, 0.0], start]] {
            run(&mut s, "sketch.line", json!({"points": line}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
        s
    };
    let leaning = [[10.0, 0.0], [14.0, 1.5], [16.0, -5.0], [11.0, -8.0]];
    let dipping = [[10.0, 0.0], [13.0, -0.4], [13.5, 7.0], [18.0, -10.0]];
    // (where the wall is picked; none to move the end)
    let (lean_at, dip_at) = (Some([13.875, 2.3125]), Some([15.970, 3.144]));
    let moves = [
        ("leaning, wall", leaning, lean_at, 0.3, 2890.807),
        ("leaning, wall", leaning, lean_at, 0.05, 2735.620),
        ("leaning, wall", leaning, lean_at, -0.05, 2677.128),
        ("leaning, end", leaning, None, -0.15, 2736.145),
        ("leaning, end", leaning, None, 0.5, 2622.668),
        ("leaning, end", leaning, None, 1.0, 2561.322),
        ("dipping, wall", dipping, dip_at, -0.9, 4495.140),
    ];
    let mut wrong = Vec::new();
    for (moved, points, wall, d, want) in moves {
        let mut s = part(points);
        let done = if let Some([r, z]) = wall {
            s.execute("solid.offset_face", &json!({"faces": [at(r, z)], "distance": d}))
        } else {
            s.execute("solid.transform_face", &json!({"face": at(3.0, 0.0), "translate": [0, 0, d]}))
        };
        wrong.extend(built_or_refused(&mut s, &format!("{moved} by {d}"), done, want));
    }
    // moved in past the bottom of the dip, the end meets the wall only beyond the crest, and would cut it away
    for d in [0.05, 0.5, 2.0] {
        let done = part(dipping).execute("solid.transform_face", &json!({"face": at(3.0, 0.0), "translate": [0, 0, d]}));
        println!("case: dipping, end by {d}: {}", if done.is_ok() { "built" } else { "refused" });
        if done.is_ok() {
            wrong.push(format!("dipping, end by {d}: built without its crest"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Three more parts whose wall leans over the moved end by 0.0024, 0.0093 and 0.0198 mm. Two moves in
/// give the volume of one, or the second is refused. The volumes are half the turn times the integral of
/// the radius squared round the wall's circle, from the inside of the lip; from its far side they would
/// be 854.614, 174.508 and 13.1015.
#[test]
fn a_second_move_under_a_smaller_lip_keeps_it() {
    let parts = [
        ([7.951, 10.176, 6.981, 3.968], 331.71_f64, "solid.transform_face", [0.2296, 0.8272], 983.4787),
        ([8.545, 9.574, 8.465, 1.766], 197.34, "solid.offset_face", [0.1827, 0.4466], 198.6627),
        ([3.449, 4.039, 3.483, 0.883], 126.39, "solid.transform_face", [0.0237, 0.1066], 13.657_565),
    ];
    let mut wrong = Vec::new();
    for (arc, turn, command, [first, second], want) in parts {
        let half = turn * std::f64::consts::PI / 360.0;
        let params = |z: f64, d: f64| {
            let at = json!([cad_geom::det::cos(half), cad_geom::det::sin(half), z]);
            if command == "solid.offset_face" { json!({"faces": [at], "distance": -d}) } else { json!({"face": at, "translate": [0, 0, d]}) }
        };
        let mut s = revolved(arc, turn);
        run(&mut s, command, params(0.0, first));
        let done = s.execute(command, &params(first, second));
        wrong.extend(built_or_refused(&mut s, &format!("second move, {turn} degrees"), done, want));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Full turns of a bulging wall, the flat end moved out and then the round wall in (#36371): the search
/// for how far the wall must carry on met it across the turn, so that it was carried on by its own
/// width and the second move was refused, "its surface opens across its seam". 0.72.0 builds them:
/// 270.3026, 5258.5512, 8077.9286 and 35190.5726 mm³. The volumes are pi times the integral of the
/// radius squared along the wall's circle, smaller by the second move, over the longer height.
#[test]
fn a_full_turns_wall_moves_in_after_its_end_moved_out() {
    for (arc, out, inward, command) in [
        ([3.708, 4.497, 3.73, 4.99], 0.199, 0.1497, "solid.offset_face"),
        ([10.964, 13.593, 12.14, 10.232], 0.3904, 0.307, "solid.transform_face"),
        ([11.315, 14.216, 9.972, 15.396], 1.0853, 0.4619, "solid.offset_face"),
        ([22.931, 25.366, 22.404, 18.311], 1.5104, 0.5493, "solid.offset_face"),
    ] {
        let mut s = revolved(arc, 360.0);
        let [r0, rm, r1, h]: [f64; 4] = arc;
        let whole = volume(&mut s);
        assert!((whole - below(arc, 360.0, 0.0)).abs() < 1e-6 * whole, "{arc:?}: {whole}");
        let end = json!([-r0 / 4.0, 0, 0]);
        let params =
            if command == "solid.offset_face" { json!({"faces": [end], "distance": out}) } else { json!({"face": end, "translate": [0, 0, -out]}) };
        run(&mut s, command, params);
        run(&mut s, "solid.offset_face", json!({"faces": [[-rm, 0, h / 2.0]], "distance": -inward}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{arc:?}: {:?}", s.model.results);
        // the wall's circle: its centre's depth and distance from the axis, and its radius
        let (ax, ay, bx, by) = (rm - r0, h / 2.0, r1 - r0, h);
        let d = 2.0 * (ax * by - ay * bx);
        let (a, b) = (ax * ax + ay * ay, bx * bx + by * by);
        let (cx, cy) = ((by * a - ay * b) / d, (ax * b - bx * a) / d);
        let radius = (cx * cx + cy * cy).sqrt() - inward;
        let at = |depth: f64| r0 + cx + (radius * radius - (depth - cy) * (depth - cy)).sqrt();
        // the same circle through the moved wall's ends and middle, from the end's new place
        let moved = [at(-out), at((h - out) / 2.0), at(h), h + out];
        let (volume, want) = (volume(&mut s), below(moved, 360.0, 0.0));
        assert!((volume - want).abs() < 1e-6 * want, "{arc:?}: {volume} against {want}");
    }
}
