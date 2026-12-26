use super::*;

/// The one body's name, volume (within `within` mm³) and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, within: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Body1" && bodies[0]["faces"] == 5, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - volume).abs() < within, "{when}: {got} against {volume}");
}

/// A cylinder of radius 100 and height 100 turned `turn` degrees about its own axis, the side past
/// the plane `y + 0.8 z = 70` cut away, and a chamfer of 3.5 on the slanted edge at `x = 95.4`.
fn chamfered(turn: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 100, "height": 100, "operation": "new"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{turn} deg")}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "F"}));
    run(&mut s, "sketch.line", json!({"points": [[74, -5], [300, -5], [300, 105], [-14, 105], [74, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "F", "distance": 600, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[95.39392, 30, 50]], "distance": 3.5}));
    s
}

/// What a chamfer of `d` on that edge leaves of the part, worked out from the part's own sizes. At
/// each point `E` of the edge the chamfer is held at `d` along each face, in the plane square to
/// the edge there (scx PF7481, PF8804): `d` straight along the flat, and an arc length of `d` along
/// the cut of that plane through the cylinder. The chamfer's face is the straight lines between the
/// two. The part is summed over heights `z`: a circle cut off at `y = 70 - 0.8 z`, less the corner
/// between that line, the circle and the chamfer's face at that height.
///
/// Its error is under 0.01 mm³, nearly all from the 40 straight steps each corner's curve is drawn
/// in: 20 steps give a volume within 0.03 of it, and the error falls with the square of the steps.
fn left_by_a_chamfer(d: f64, steps: u32) -> f64 {
    const R: f64 = 100.0;
    // Eight-point Gauss: the places in -1..1, each with its weight.
    let half = [
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
    ];
    let gauss: Vec<(f64, f64)> = half.iter().flat_map(|&(x, w)| [(-x, w), (x, w)]).collect();
    // Where the chamfer meets the flat and the cylinder, for the edge's point at `y`.
    let rails = |y: f64| {
        let (x, z) = ((R * R - y * y).sqrt(), (70.0 - y) / 0.8);
        // Along the edge, not of unit length: only its direction counts.
        let t = [-y / x, 1.0, -1.25];
        // Along the flat, square to the edge, into the part.
        let e = [t[2] - 0.8 * t[1], 0.8 * t[0], -t[0]];
        let into = d.copysign(-e[0]) / (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        let flat = [x + into * e[0], y + into * e[1], z + into * e[2]];
        // The cylinder's points at the angle `a` in the plane through `E` square to the edge, and
        // how far round that curve is from `E`. The part is on the side of smaller `y + 0.8 z`.
        let from = y.det_atan2(x);
        let height = |a: f64| z - ((R * a.det_cos() - x) * t[0] + (R * a.det_sin() - y) * t[1]) / t[2];
        let rise = |a: f64| R * (a.det_sin() * t[0] - a.det_cos() * t[1]) / t[2];
        let way = if R * (from + 1e-5).det_sin() + 0.8 * height(from + 1e-5) < 70.0 { 1.0 } else { -1.0 };
        let speed = |a: f64| (R * R + rise(a) * rise(a)).sqrt();
        let round = |u: f64| gauss.iter().map(|&(p, w)| 0.5 * w * u * speed(from + way * u * 0.5 * (p + 1.0))).sum::<f64>();
        let turn = root(|u| round(u) - d, d / R / 1.5, d / R);
        let a = from + way * turn;
        (flat, [R * a.det_cos(), R * a.det_sin(), height(a)])
    };
    let slice = |z: f64| {
        let cut = 70.0 - 0.8 * z;
        let edge = [(R * R - cut * cut).sqrt(), cut];
        let mut corner = vec![edge];
        for k in 0..=steps {
            let q = f64::from(k) / f64::from(steps);
            let at = |y: f64| {
                let (a, b) = rails(y);
                [0, 1, 2].map(|i| (1.0 - q) * a[i] + q * b[i])
            };
            let [x, y, _] = at(root(|y| at(y)[2] - z, cut, cut + 0.5));
            corner.push([x, y]);
        }
        let last = corner[corner.len() - 1];
        let next = corner.iter().cycle().skip(1);
        let straight = 0.5 * corner.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs();
        let turn = (last[1].det_atan2(last[0]) - edge[1].det_atan2(edge[0])).abs();
        let whole = R * R * (std::f64::consts::FRAC_PI_2 + (cut / R).det_asin()) + cut * edge[0];
        whole - straight - 0.5 * R * R * (turn - turn.det_sin())
    };
    let places = (0..8).flat_map(|band| gauss.iter().map(move |&(p, w)| (12.5 * (f64::from(band) + 0.5 * (p + 1.0)), 6.25 * w)));
    places.map(|(z, w)| w * slice(z)).sum()
}

/// Where `f`, nearly straight between `a` and `b`, is zero.
fn root(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let (mut a, mut b) = (a, b);
    let (mut fa, mut fb) = (f(a), f(b));
    for _ in 0..12 {
        if fa == fb || fb.abs() < 1e-13 {
            break;
        }
        (a, b, fa) = (b, b - fb * (b - a) / (fb - fa), fb);
        fb = f(b);
    }
    b
}

/// #36895: `chamfer-on-a-slanted-flat-beside-a-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`chamfered`] with a turn of 217 degrees, which puts the cylinder's seam across the edges beside
/// the chamfered one. The turn leaves the part as it is, but there 0.69.0's chamfer took 919.690 of
/// it, where it took 773.958 at a turn of 35, whose seam is in the part cut away. Held at 3.5 along
/// each face it takes 780.415.
///
/// The design opens as saved, the note says Body1 came out differently, and Undo shows the chamfer
/// of the size asked for, which the part also gets at a turn of 35.
///
/// Test change: main's test wants 2143595.471 for both, the volume 0.69.0 made at a turn of 35,
/// which is 6.456 more than a chamfer of 3.5 leaves by either way to measure it (along the
/// cylinder, or straight across, 0.02 apart). scx holds the distance along each face at every point
/// of the edge (PF7481, PF8804), and [`left_by_a_chamfer`] works that volume out. Allowed off it:
/// 1e-6 mm over the part's 103277 mm² of faces, and the sum's own 0.01.
#[test]
fn a_chamfer_0_69_0_made_too_wide_beside_a_seam_gets_its_size() {
    let want = left_by_a_chamfer(3.5, 40);
    assert!((want - left_by_a_chamfer(3.5, 20)).abs() < 0.03, "the sum's error is as small as said: {want}");
    let within = 1e-6 * 103_277.0 + 0.01;
    let saved = 2143449.740029117;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-on-a-slanted-flat-beside-a-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", saved, 1e-3);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved, 1e-3);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", want, within);
    holds(&mut chamfered(35.0), "turned 35", want, within);
}

/// The hole of [`hole_rim_chamfered`]: its axis at `(HOLE_X, HOLE_Y)`, of radius `HOLE_R`.
const HOLE_X: f64 = 5.719_804_520_126_89;
const HOLE_Y: f64 = 11.088;
const HOLE_R: f64 = 4.032;

/// A 45 x 30 x 15 block with its top edge at `x = 0` chamfered 8.288, turned `turn` degrees about
/// the upright line the hole is then drilled along, the hole, and a chamfer of `distance` on the
/// hole's rim on the slanted face, picked `turn` degrees on from where it was.
fn hole_rim_chamfered(turn: f64, distance: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 45, "width": 30, "height": 15, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 15, 15]], "distance": 8.288}));
    if turn != 0.0 {
        run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "origin": [HOLE_X, HOLE_Y, 0], "angle": format!("{turn} deg")}));
    }
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [HOLE_X, HOLE_Y, -1], "axis": [0, 0, 1], "radius": HOLE_R, "height": 40, "operation": "cut", "targets": ["A"]}),
    );
    let at = (90.0 + turn).to_radians();
    let pick = [HOLE_X + HOLE_R * solidcraft_math::det::cos(at), HOLE_Y + HOLE_R * solidcraft_math::det::sin(at), 6.712 + HOLE_X];
    run(&mut s, "solid.chamfer", json!({"edges": [pick], "distance": distance}));
    s
}

/// The volume of [`hole_rim_chamfered`] before the rim's chamfer. The block is 45 x 30 x 15 less
/// the corner 30 x 8.288^2 / 2. The slanted face is `z = z0 + u` with `u = x - HOLE_X` and
/// `z0 = 6.712 + HOLE_X`, the top `u = h = 15 - z0`. The hole takes `min(z0 + u, 15)` over its
/// disc: `pi r^2 z0`, `u` summing to nothing over the disc, less `u - h` over the part past
/// `u = h`, which is `2 s^3 / 3 - h (r^2 acos(h / r) - h s)` with `s = sqrt(r^2 - h^2)`.
fn hole_drilled() -> f64 {
    let (r, z0) = (HOLE_R, 6.712 + HOLE_X);
    let h = 15.0 - z0;
    let s = (r * r - h * h).sqrt();
    let past = 2.0 * s * s * s / 3.0 - h * (r * r * solidcraft_math::det::acos(h / r) - h * s);
    45.0 * 30.0 * 15.0 - 30.0 * 8.288 * 8.288 / 2.0 - (std::f64::consts::PI * r * r * z0 - past)
}

/// What chamfers of 1.444, 1.0, and 0.6 take off that rim. At the angle `f` round the hole the
/// wall and the slanted face have their outward normals `b` apart, `cos b = cos f / sqrt(2)`, so a
/// chamfer of distance `d` touches both where a ball of radius `d / tan(b / 2)` inside the material
/// does, its centre in the upright half-plane at `f`. The straight lines between the two touching
/// points make the chamfer's face. These are the volumes between it and the two faces, below the
/// top at `z = 15`, integrated round the hole from that alone, not read from a build. The rim runs
/// on past the slanted face's edge until the chamfer is above the top.
///
/// On scx a chamfer's distance is measured along each face in the plane square to the
/// edge (behaviour decision 99), so on the wall it is an arc of that length, not the ball's touching
/// point. The same volumes under that rule, integrated along the rim from the hole and the slanted
/// face alone, are 24.01373, 11.18396 and 3.91324 where the ball's are 25.834, 11.773 and 4.038.
const TAKEN_1_444: f64 = 24.0137;
const TAKEN_1_0: f64 = 11.1840;
const TAKEN_0_6: f64 = 3.9132;

/// #38020: `turn` moves the hole's seam round the rim. At turns of 0, 20, and 80 it lies on the
/// top face's rim under the chamfer's end, and at 180, 240, 280, and 320 it splits the slanted rim
/// into two long pieces: the chamfer took from 8.153 to 19.234 there, where it takes 24.0137. At 40
/// and 340 it was right. The chamfer is one face, beside the eight of the drilled block, or two
/// where the seam cuts the slanted rim.
///
/// The rim's end is 50.43 degrees round from +X, and the seam 35.13 less the turn. On the wall the
/// chamfer runs on past the rim's end, back to 4.88 degrees for 1.444 and to 25.02 for 1.0, where
/// its lower line is level with the top. So it runs over the seam at turns up to 30 and from 45 on
/// (from the rim's other end) for 1.444, and at 10 for 1.0, though the seam is up to 45 degrees
/// from the rim's end.
///
/// Test change (r45, behaviour decision 99): the volumes are those of distances held along the
/// faces ([`TAKEN_1_444`]).
#[test]
fn a_chamfer_on_a_holes_rim_has_its_size_where_its_end_runs_over_the_seam() {
    for turn in [0.0, 20.0, 25.0, 30.0, 40.0, 45.0, 50.0, 80.0, 180.0, 240.0, 280.0, 320.0, 340.0] {
        let mut s = hole_rim_chamfered(turn, 1.444);
        let m = run(&mut s, "inspect.measure", json!({}));
        let faces = m["total"]["faces"].as_u64().unwrap();
        let cut = (180.0..=320.0).contains(&turn);
        assert!(faces == 9 || (cut && faces == 10), "turned {turn}: {m}");
        let got = hole_drilled() - volume(&mut s);
        assert!((got - TAKEN_1_444).abs() < 2e-3, "turned {turn}: took {got}");
    }
    let got = hole_drilled() - volume(&mut hole_rim_chamfered(10.0, 1.0));
    assert!((got - TAKEN_1_0).abs() < 2e-3, "1.0, turned 10: took {got}");
    let got = hole_drilled() - volume(&mut hole_rim_chamfered(0.0, 0.6));
    assert!((got - TAKEN_0_6).abs() < 2e-3, "0.6, short of the seam: took {got}");
}

/// #38020: `chamfer-hole-rim-past-a-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`hole_rim_chamfered`] with no turn and a distance of 1.444, the chamfer 0.69.0 made too
/// narrow. The design opens as saved, the note says A came out differently, and Undo shows the
/// chamfer of its set size.
///
/// Test change (r45, behaviour decision 99): the volumes are those of distances held along the
/// faces ([`TAKEN_1_444`]).
#[test]
fn a_chamfer_0_69_0_made_too_narrow_past_a_seam_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-hole-rim-past-a-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 18580.323660336857;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = hole_drilled() - volume(&mut s);
    assert!((got - TAKEN_1_444).abs() < 2e-3, "rebuilt: took {got}");
}
