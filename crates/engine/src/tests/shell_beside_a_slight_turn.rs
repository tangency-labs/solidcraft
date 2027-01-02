use super::*;
use std::path::Path;

/// A bar 16 wide along x, its top flat to y = 0.79 and bent up from there (or, `curved`, one spline
/// right across, a little bent at y = -8 already), its +x end cut off `lean` from square and the
/// end's top edge rounded `round`.
fn leaning_bar(curved: bool, lean: f64, round: f64) -> Session {
    let mut s = Session::default();
    let side = json!({"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": side, "name": "S0"}));
    if curved {
        run(&mut s, "sketch.spline.control_point", json!({"points": [[-8, 8], [-3.686, 8], [5.271, 8], [8, 11]], "degree": 2}));
    } else {
        run(&mut s, "sketch.line", json!({"points": [[-8, 8], [0.7925, 8]]}));
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0.7925, 8], [5.271, 8], [8, 11]], "degree": 2}));
    }
    run(&mut s, "sketch.line", json!({"points": [[8, 11], [8, 0], [-8, 0], [-8, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 40, "operation": "new", "body_name": "B"}));
    let t = lean.to_radians().det_tan();
    let past = json!([[-30.0 * t, -30], [60, -30], [60, 30], [30.0 * t, 30], [-30.0 * t, -30]]);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"}));
    run(&mut s, "sketch.line", json!({"points": past}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[-3.644875 * t, -3.644875, 8]], "radius": round}));
    s
}

/// [`leaning_bar`] rounded 2, its straight top edge at y = -8 chamfered 0.4 on round the end;
/// shelled to a wall of `wall`, open at the bottom.
fn shelled(lean: f64, wall: f64) -> std::result::Result<f64, String> {
    let mut s = leaning_bar(false, lean, 2.0);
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

/// #38322: a wall so thick that the insets of the top and the side meet before they reach the
/// chamfer's, all along it: on the straight edge, round the bend and down the leaning end. The
/// chamfer was refused as narrower than the wall wherever a face beside it is curved. The hollow is
/// the one the bar has without the chamfer, so the shell weighs what the plain bar's does, less
/// what the chamfer took.
#[test]
fn a_wall_that_uses_up_a_chamfer_on_a_curved_rim_leaves_the_plain_hollow() {
    let wall = |thickness: f64| json!({"faces": [[-20, 0, 4]], "thickness": thickness});
    for (lean, round, distance, angle, thickness) in [(-2.0, 1.5, 0.2, 45, 0.5), (3.0, 3.0, 0.3, 45, 1.0), (1.0, 3.0, 0.2, 30, 0.5)] {
        let what = format!("{distance} at {angle} degrees, the end {lean} off square, a wall of {thickness}");
        let mut plain = leaning_bar(true, lean, round);
        let before = volume(&mut plain);
        run(&mut plain, "solid.shell", wall(thickness));
        let mut s = leaning_bar(true, lean, round);
        run(&mut s, "solid.chamfer", json!({"edges": [[-10, -8, 8]], "distance": distance, "angle": format!("{angle} deg")}));
        let taken = before - volume(&mut s);
        assert!(taken > 0.05, "{what}: the chamfer takes {taken}");
        s.execute("solid.shell", &wall(thickness)).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let (got, want) = (volume(&mut s), volume(&mut plain) - taken);
        assert!((got - want).abs() < 3e-4, "{what}: {got}, not {want}");
    }
}

/// #38322: a chamfer that the wall has used up on one part of its edge and not on the next built
/// before with "Certify geometry" off, as in the app, and still does.
#[test]
fn a_wall_that_uses_up_a_chamfer_on_one_part_of_its_edge_still_builds() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = leaning_bar(true, 3.0, 3.0);
        run(&mut s, "solid.chamfer", json!({"edges": [[-10, -8, 8]], "distance": 0.2, "angle": "60 deg"}));
        run(&mut s, "solid.shell", json!({"faces": [[-20, 0, 4]], "thickness": 0.5}));
    });
}

/// #38322: the wall has used up a chamfer along the straight edge but not down the leaning end,
/// where the faces are 90 + `lean` degrees apart. What is left of it there cuts a sliver off the
/// plain bar's hollow: a triangle on the inset's strip, as wide as the strip less what each corner
/// takes off it (`wall` times the tangent of half its turn). It runs down the end's flat part and
/// somewhat into the round. Taken out along the straight edge only, the shell was refused.
#[test]
fn a_chamfer_used_up_but_for_the_leaning_end_keeps_its_strip_there() {
    solidcraft_kernel::rigor::following_designs(|| {
        let shell = |wall: f64| json!({"faces": [[-20, 0, 4]], "thickness": wall});
        for (lean, round, distance, flip, wall) in [(3.0_f64, 3.0, 0.4, false, 1.0), (5.0, 1.5, 0.2, true, 0.5)] {
            let what = format!("{distance}, flipped {flip}, the end {lean} off square, a wall of {wall}");
            let mut plain = leaning_bar(true, lean, round);
            let before = volume(&mut plain);
            run(&mut plain, "solid.shell", shell(wall));
            let mut s = leaning_bar(true, lean, round);
            run(&mut s, "solid.chamfer", json!({"edges": [[-10, -8, 8]], "distance": distance, "angle": "60 deg", "flip": flip}));
            let taken = before - volume(&mut s);
            s.execute("solid.shell", &shell(wall)).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let more = volume(&mut s) - (volume(&mut plain) - taken);
            let (a, b) = (60.0_f64.to_radians(), (30.0 - lean).to_radians());
            let strip = distance * (a + b).det_sin() / b.det_sin() - wall * ((0.5 * a).det_tan() + (0.5 * b).det_tan());
            let section = 0.5 * strip * strip * a.det_sin() * b.det_sin() / (a + b).det_sin();
            let flat = 8.0 - round - wall;
            let longest = flat + round * std::f64::consts::FRAC_PI_2;
            assert!(section * flat < more && more < section * longest, "{what}: {more}, not {section} along {flat} to {longest}");
        }
    });
}

/// `shell-after-a-distance-angle-chamfer-0.70.0.sc` was saved by SolidCraft 0.70.0 (#38322): the
/// bar 2 degrees off square and rounded 1.5, chamfered 0.21 at 60 degrees, shelled to 0.5. Its
/// chamfer was the wrong size (#37076), and at the right one the shell is still refused. The design
/// opens with the body it was saved with, keeps it once checked, and says that the shell cannot be
/// rebuilt.
#[test]
fn a_shell_after_a_distance_angle_chamfer_saved_by_0_70_0_opens_as_saved() {
    solidcraft_kernel::rigor::following_designs(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-after-a-distance-angle-chamfer-0.70.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = 542.7055677601305;
        assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.70.0 saved it");
        let said = s.settle_recheck(true).join(" ");
        assert!(rel(volume(&mut s), saved) < 1e-9, "kept as 0.70.0 saved it: {said}");
        assert!(said.contains("Shell1 can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
        let failed: Vec<_> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect();
        assert_eq!(failed, ["Shell1"]);
    });
}

/// A block 40 x 16 x 12 whose side at y = 0 bulges by `bulge` times a uniform cubic B-spline's
/// basis function about its `at`th of 24 control points, 40/23 apart. `bevel`: a flat 45 degrees
/// across the top edge there, that far down and in where the side is straight.
fn bulged_block(at: usize, bulge: f64, bevel: Option<f64>) -> Session {
    let mut s = Session::default();
    let points: Vec<_> = (0..24).map(|i| json!([40.0 * f64::from(i) / 23.0, if usize::try_from(i) == Ok(at) { -bulge } else { 0.0 }])).collect();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": points, "degree": 3}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 16], [0, 16], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 12, "operation": "new", "body_name": "B"}));
    if let Some(c) = bevel {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-5, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "K"}));
        run(&mut s, "sketch.line", json!({"points": [[6.0 + c, 18], [-6, 6.0 - c], [-6, 18], [6.0 + c, 18]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 50, "operation": "cut"}));
    }
    s
}

/// How much more the shell of the bevelled [`bulged_block`] weighs, open at the bottom, than the
/// plain block's less what the bevel took: what is left of the bevel in the hollow.
fn left_in_the_hollow(at: usize, bulge: f64, bevel: f64, wall: f64) -> f64 {
    let shell = json!({"faces": [[20, 8, 0]], "thickness": wall});
    let [plain, bevelled] = [None, Some(bevel)].map(|bevel| {
        let mut s = bulged_block(at, bulge, bevel);
        let solid = volume(&mut s);
        run(&mut s, "solid.shell", shell.clone());
        solid - volume(&mut s)
    });
    plain - bevelled
}

/// A wall uses up a bevel but for a bulge of the side, where the bevel is wider. Its leg is c where
/// the side is straight and its inset meets the top's c - (2 - sqrt(2)) d in from the side's there,
/// so it has gone. At the bulge the side's inset lies further out: at x, by how much the highest of
/// the circles of radius d about the side's points stays under d. A triangle on the rest of the leg,
/// half its square, is cut off the hollow: 0.00768 mm³ in all, where the bulge is
/// 0.4803 (2/3 - u² + u³/2) for u < 1 and 0.4803 (2 - u)³/6 on to 2, u control points from its middle.
/// Asked at 17 places along the edge, the bevel was taken out at the bulge too.
#[test]
fn a_chamfer_wider_at_a_bulge_stays_in_the_hollow_there() {
    solidcraft_kernel::rigor::following_designs(|| {
        let (leg, bulge, wall) = (0.7503, 0.4803, 1.601_f64);
        let out = |x: f64| {
            let u = (x * 23.0 / 40.0).abs();
            let rest = (2.0 - u).max(0.0);
            bulge * if u < 1.0 { 2.0 / 3.0 - u * u + u * u * u / 2.0 } else { rest * rest * rest / 6.0 }
        };
        let mut want = 0.0;
        for i in 0..400 {
            let x = (f64::from(i) + 0.5) / 200.0;
            let inset = (-400..=400)
                .map(|j| f64::from(j) / 400.0)
                .map(|part| wall * (1.0 - part * part).sqrt() - out(x + wall * part))
                .fold(f64::NEG_INFINITY, f64::max);
            let rest = (leg + (2f64.sqrt() - 1.0) * wall - inset).max(0.0);
            want += rest * rest / 2.0 / 200.0 * 2.0;
        }
        assert!((want - 0.00768).abs() < 1e-6, "{want}");
        let left = left_in_the_hollow(18, bulge, leg, wall);
        assert!((left - want).abs() < 1e-4, "{left}, not {want}");
    });
}

/// Here the wall has used up the bevel all along it, at the bulge too, but the hollow does not close
/// without it. Such a shell is made with the bevel's inset left in, as before, and weighs the same.
#[test]
fn a_shell_refused_without_its_used_up_chamfer_is_made_with_it() {
    solidcraft_kernel::rigor::following_designs(|| {
        let left = left_in_the_hollow(9, 0.07675, 0.7193, 1.535);
        assert!(left.abs() < 3e-4, "{left}");
    });
}
