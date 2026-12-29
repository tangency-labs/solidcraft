//! Offset Face on a plate's side where a boss's foot round (#39443) or foot chamfer (#41009) runs
//! over the plate's rounded corner beside that side.

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// A boss of radius `b` and height `h` at (`x`, `y`) with a foot round of radius `f`, or a foot
/// `chamfer` of that size.
#[derive(Clone, Copy)]
struct Boss {
    b: f64,
    h: f64,
    f: f64,
    x: f64,
    y: f64,
    chamfer: bool,
}

impl Boss {
    /// The boss joined to the plate P, `t` thick, and its foot rounded or chamfered.
    fn on_plate(&self, s: &mut Session, t: f64) {
        let boss = json!({"base": [self.x, self.y, t - 1.0], "radius": self.b, "height": self.h + 1.0, "operation": "join", "targets": ["P"]});
        run(s, "solid.cylinder", boss);
        let foot = json!([[self.x - self.b, self.y, t]]);
        if self.chamfer {
            run(s, "solid.chamfer", json!({"body": "P", "distance": self.f, "edges": foot}));
        } else {
            run(s, "solid.fillet", json!({"body": "P", "radius": self.f, "edges": foot}));
        }
    }
}

/// The plate from `-l / 2` in x, `w` wide about y 0 and `t` thick, its corners rounded `c`, with
/// `bosses` near its +x corners.
struct Plate<'b> {
    l: f64,
    w: f64,
    t: f64,
    c: f64,
    bosses: &'b [Boss],
}

impl Plate<'_> {
    fn made(&self) -> Session {
        let (x, y, z) = (self.l / 2.0, self.w / 2.0, self.t / 2.0);
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-x, -y, 0], "length": self.l, "width": self.w, "height": self.t, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": self.c, "edges": [[x, y, z], [x, -y, z], [-x, y, z], [-x, -y, z]]}));
        for o in self.bosses {
            o.on_plate(&mut s, self.t);
        }
        s
    }

    /// The volume with the +x side moved out by `d`: the plate, the bosses and their foot rounds.
    /// A foot round is `f (1 - cos a)` high at `b + f (1 - sin a)` from the boss's axis, a chamfer
    /// `f (1 - u)` at `b + f u`, over the part of the circle there that lies on the plate. The circle of radius `r` about the axis,
    /// `s` from the corner's, leaves the corner's circle where the cosine of its angle from the
    /// line through both is `(c^2 - s^2 - r^2) / (2 s r)`.
    fn volume(&self, d: f64) -> f64 {
        let mut v = ((self.l + d) * self.w - (4.0 - PI) * self.c * self.c) * self.t;
        for o in self.bosses {
            let (cx, cy) = (self.l / 2.0 + d - self.c, self.w / 2.0 - self.c);
            let (dx, dy) = (o.x - cx, o.y.abs() - cy);
            let s = (dx * dx + dy * dy).sqrt();
            v += PI * o.b * o.b * o.h;
            let n = 20_000;
            let step = PI / 2.0 / f64::from(n);
            for i in 0..n {
                let a = (f64::from(i) + 0.5) * step;
                let u = a / (PI / 2.0);
                let (r, high, wide) = if o.chamfer {
                    (o.b + o.f * u, o.f * (1.0 - u), o.f / f64::from(n))
                } else {
                    (o.b + o.f * (1.0 - a.det_sin()), o.f * (1.0 - a.det_cos()), o.f * a.det_cos() * step)
                };
                let cos = (self.c * self.c - s * s - r * r) / (2.0 * s * r);
                let off = if cos < 1.0 { cos.max(-1.0).det_acos() } else { 0.0 };
                v += high * r * 2.0 * (PI - off) * wide;
            }
        }
        v
    }

    /// The +x side moved out by `d`: the volume, and no face comes or changes its name. One goes
    /// only where a foot round in two pieces no longer runs over the corner and is whole.
    fn moves(&self, d: f64) {
        let mut s = self.made();
        assert!(rel(volume(&mut s), self.volume(0.0)) < 1e-7, "before {d}");
        let before = names(&mut s);
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[self.l / 2.0, 0, self.t / 2.0]], "distance": d}));
        let (got, want) = (volume(&mut s), self.volume(d));
        assert!(rel(got, want) < 1e-7, "by {d}: {got}, want {want}");
        let after = names(&mut s);
        assert!(after.iter().all(|n| before.contains(n)), "by {d}: {after:?}, before {before:?}");
        assert!(after.len() == before.len() || d > 0.0, "by {d}: {after:?}, before {before:?}");
    }
}

fn names(s: &mut Session) -> Vec<String> {
    let faces = run(s, "model.faces", json!({"body": "P"}));
    let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    names.sort();
    names
}

/// The issue's first part, and one whose foot round the corner cuts only just, which 0.72.0 moved
/// without the corner: 5739.517 for the 5716.155 it is by -0.578.
#[test]
fn a_side_moves_beside_a_foot_round_that_runs_over_its_corner() {
    let boss = Boss { b: 5.77, h: 11.63, f: 1.208, x: 20.453, y: 19.777, chamfer: false };
    let plate = Plate { l: 55.4, w: 53.7, t: 6.74, c: 8.01, bosses: &[boss] };
    plate.moves(0.263);
    plate.moves(1.5);
    let boss = Boss { b: 4.53, h: 8.0, f: 0.508, x: 9.099, y: 12.545, chamfer: false };
    let plate = Plate { l: 35.0, w: 36.44, t: 4.54, c: 11.28, bosses: &[boss] };
    plate.moves(-0.578);
    plate.moves(0.4);
}

/// A boss at each end of the side: the two corners come off one after the other.
#[test]
fn a_side_moves_between_two_foot_rounds_that_run_over_its_corners() {
    let boss = Boss { b: 3.443, h: 8.0, f: 1.374, x: 19.862, y: 18.193, chamfer: false };
    let bosses = [boss, Boss { y: -18.193, ..boss }];
    let plate = Plate { l: 52.47, w: 48.49, t: 7.67, c: 9.92, bosses: &bosses };
    plate.moves(-1.248);
    plate.moves(0.8);
}

/// #41009: a foot chamfer that runs over the corner is cut by the corner's wall. With the side moved
/// it hung over the corner whole: 12684.014 for the first plate's 12681.516, 9942.057 for the
/// second's 9932.133 and 6259.935 for the third's 6259.427.
#[test]
fn a_side_moves_beside_a_foot_chamfer_that_runs_over_its_corner() {
    for (l, w, t, c, b, f, d, x, y) in [
        (46.52, 38.41, 6.88, 10.63, 6.754, 0.957, -0.412, 14.915, 11.247),
        (38.83, 52.52, 4.95, 10.52, 3.797, 0.407, -0.218, 14.559, 18.839),
        (38.07, 33.13, 4.73, 9.86, 4.982, 1.255, 0.245, 11.873, 10.018),
    ] {
        let boss = Boss { b, h: 8.0, f, x, y, chamfer: true };
        Plate { l, w, t, c, bosses: &[boss] }.moves(d);
    }
}

/// #41009: a foot round that runs over the moved side itself, and two feet of which the rounds meet
/// the same side, can't be moved yet. The corners stayed behind with nothing said, 21946.779 for
/// 21886.396 in the first and 11284.415 for 11269.100 in the second. Refused, the part as it was.
#[test]
fn a_side_that_would_leave_its_corner_behind_is_refused() {
    let round = |b, f, x, y| Boss { b, h: 8.0, f, x, y, chamfer: false };
    let one = [round(7.822, 1.318, 13.404, 20.071)];
    let two = [round(7.449, 0.453, 16.21, 5.714), round(7.449, 0.453, 16.21, -5.714)];
    for (l, w, t, c, d, bosses) in [(44.86, 59.35, 8.08, 9.67, -1.11, &one[..]), (49.14, 30.59, 6.29, 11.99, -0.111, &two[..])] {
        let plate = Plate { l, w, t, c, bosses };
        let mut s = plate.made();
        let before = volume(&mut s);
        let moved = s.execute("solid.offset_face", &json!({"body": "P", "faces": [[l / 2.0, 0, t / 2.0]], "distance": d}));
        assert!(moved.is_err(), "{moved:?}: {}", volume(&mut s));
        assert!(rel(volume(&mut s), before) < 1e-9);
    }
}

/// #41009: a side that leans, its corners of 84.9 and 62.7 degrees narrower than a right angle. A
/// second try left them where they were: 20364.689 for 20315.565 in the first, 8831.388 for
/// 8820.409 in the second. In the third (#41187) the corner at the foot, of 84.1 degrees, was taken for
/// a lug's narrow tip: 14582.113 for 14524.303. Refused, the part as it was.
#[test]
fn a_leaning_side_that_would_leave_its_corner_behind_is_refused() {
    let chamfer = Boss { b: 2.108, h: 10.863, f: 0.699, x: 39.383, y: 3.985, chamfer: true };
    let round = Boss { b: 2.907, h: 6.217, f: 0.303, x: 26.244, y: 6.927, chamfer: false };
    let narrow = Boss { b: 2.079, h: 9.463, f: 1.199, x: 23.856, y: 2.678, chamfer: false };
    for (from, to, t, c, o, side, d) in [
        ([44.29, 0.0], [40.447, 43.015], 11.409, 7.77, chamfer, [42.306_727_441_739_89, 22.198_925_082_893_28], -0.671),
        ([35.188, 0.0], [17.625, 34.009], 10.278, 8.826, round, [24.315_095_104_466_55, 21.054_297_249_456_077], -0.078),
        ([31.436, 0.0], [25.893, 53.299], 9.944, 7.236, narrow, [28.6645, 26.6495], -1.073),
    ] {
        let mut s = Session::default();
        let corners = [[0.0, 0.0], from, to, [0.0, to[1]]];
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "O"}));
        for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            run(&mut s, "sketch.line", json!({"points": [a, b]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "O", "distance": t, "operation": "new", "body_name": "P"}));
        let edges = [from, to].map(|[x, y]| [x, y, t / 2.0]);
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": edges}));
        o.on_plate(&mut s, t);
        let before = volume(&mut s);
        let face = [side[0], side[1], t / 2.0];
        let moved = s.execute("solid.offset_face", &json!({"body": "P", "faces": [face], "distance": d}));
        assert!(moved.is_err(), "{moved:?}: {}", volume(&mut s));
        assert!(rel(volume(&mut s), before) < 1e-9);
    }
}

/// A side moved in under the foot chamfers of a boss at each end cuts them, where they were left
/// whole and hung over it, 26005.034. 26002.4928 is the plate, the bosses, and `f (1 - u)` over the
/// part on the plate of each circle of radius `b + f u` about a boss, summed over `u` and the angle:
/// each chamfer runs over the corner's round and the straight side.
#[test]
fn a_side_moved_in_under_two_foot_chamfers_cuts_them() {
    let (l, w, t) = (60.135, 41.9822, 10.0465);
    let boss = Boss { b: 3.6165, h: 14.9742, f: 1.2692, x: 55.2472, y: 34.1381, chamfer: true };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8.2865, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    boss.on_plate(&mut s, t);
    Boss { y: w - boss.y, ..boss }.on_plate(&mut s, t);
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": -0.7912}));
    let got = volume(&mut s);
    assert!((got - 26_002.492_8).abs() < 1e-3, "{got}");
}

/// #41009: a foot round at one corner and a bore with a chamfered edge that cuts the other. Neither
/// corner comes off, and the one at the foot stayed behind: 5817.854 for 5787.573. Refused as in
/// 0.73.0, the part as it was.
#[test]
fn a_side_between_a_foot_round_and_a_chamfered_bore_is_refused() {
    let (l, w, t) = (36.224, 37.917, 4.687);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 10.296, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    Boss { b: 2.659, h: 5.517, f: 1.391, x: 27.5237, y: 3.2151, chamfer: false }.on_plate(&mut s, t);
    let (x, y, r) = (28.3198, 31.0279, 5.065);
    run(&mut s, "solid.cylinder", json!({"base": [x, y, -1], "radius": r, "height": t + 2.0, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.chamfer", json!({"body": "P", "distance": 1.538, "edges": [[x - r, y, t]]}));
    let before = volume(&mut s);
    let moved = s.execute("solid.offset_face", &json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": -0.8436}));
    assert!(moved.is_err(), "{moved:?}: {}", volume(&mut s));
    assert!(rel(volume(&mut s), before) < 1e-9);
}

/// #41187: a foot round at one corner, and a bore whose chamfered edge lies 0.007 mm inside the other
/// corner's round before the move and runs 0.088 mm over it after. Both corners came along, but the plate's top has
/// one outline fewer then, and a second try left them behind: 10826.113. 10819.671 is the plate less
/// the bore, the boss, `f (1 - cos a)` over the part on the plate of each circle of radius
/// `b + f (1 - sin a)` about the boss, less `f (1 - u)` over that of radius `r + f u` about the bore,
/// summed over `a`, `u` and the angle.
#[test]
fn a_side_moves_where_a_bores_chamfer_opens_over_its_corner() {
    let (l, w, t) = (51.081, 31.859, 6.924);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 10.052, "edges": [[l, 0, t / 2.0]]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 6.447, "edges": [[l, w, t / 2.0]]}));
    Boss { b: 2.561, h: 7.731, f: 0.829, x: 46.849, y: 6.4446, chamfer: false }.on_plate(&mut s, t);
    let (x, y, r) = (46.3526, 26.1231, 4.142);
    run(&mut s, "solid.cylinder", json!({"base": [x, y, -1], "radius": r, "height": t + 2.0, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.chamfer", json!({"body": "P", "distance": 0.438, "edges": [[x - r, y, t]]}));
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": -0.1022}));
    let got = volume(&mut s);
    assert!((got - 10_819.671).abs() < 1e-3, "{got}");
}

/// #41187: a hole that is not round, or a ball's dimple, far from the side stays as it is, and the side
/// moves with its corners past the foot chamfer as without it. The holes take the ellipse's area times
/// the plate's thickness, and half the ball.
#[test]
fn a_side_moves_beside_a_foot_with_any_hole_elsewhere() {
    let boss = [Boss { b: 6.754, h: 8.0, f: 0.957, x: 14.915, y: 11.247, chamfer: true }];
    let plate = Plate { l: 46.52, w: 38.41, t: 6.88, c: 10.63, bosses: &boss };
    for (ellipse, takes) in [(true, PI * 4.0 * 2.5 * plate.t), (false, 2.0 / 3.0 * PI * 2.5 * 2.5 * 2.5)] {
        let mut s = plate.made();
        if ellipse {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "E"}));
            run(&mut s, "sketch.ellipse", json!({"center": [-14.26, 0], "major": [-10.26, 0], "minor_radius": 2.5}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 10, "operation": "cut", "targets": ["P"]}));
        } else {
            run(&mut s, "solid.sphere", json!({"center": [-14.26, 0, plate.t], "radius": 2.5, "operation": "cut", "targets": ["P"]}));
        }
        let (got, want) = (volume(&mut s), plate.volume(0.0) - takes);
        assert!(rel(got, want) < 1e-7, "before: {got}, want {want}");
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[plate.l / 2.0, 0, plate.t / 2.0]], "distance": -0.412}));
        let (got, want) = (volume(&mut s), plate.volume(-0.412) - takes);
        assert!(rel(got, want) < 1e-7, "{got}, want {want}");
    }
}

/// The issue's first plate made at its moved size: the foot round runs over the corner by 0.09 and
/// by 0.02 mm, where its line on the corner's wall rises 0.003 and 0.0002 mm over the plate's top.
/// 0.72.0 refused both as larger than the faces allow.
#[test]
fn a_foot_round_builds_that_only_just_runs_over_a_corner() {
    for d in [0.15, 0.28] {
        let boss = Boss { b: 5.77, h: 11.63, f: 1.208, x: 20.453 - d / 2.0, y: 19.777, chamfer: false };
        let plate = Plate { l: 55.4 + d, w: 53.7, t: 6.74, c: 8.01, bosses: &[boss] };
        let got = volume(&mut plate.made());
        assert!(rel(got, plate.volume(0.0)) < 1e-7, "{d}: {got}, want {}", plate.volume(0.0));
    }
}

/// A foot round that runs over a chamfered rim by 0.008 mm builds as before: the block less its
/// chamfer, the boss and the whole foot round. What the rim cuts off the round is far under the
/// tolerance: it is `0.008^2 / (2 * 0.607)`, 0.00005 mm, high there.
#[test]
fn a_foot_round_builds_that_only_just_runs_over_a_chamfered_rim() {
    let (l, w, t) = (38.259, 41.272, 5.285);
    let (b, h, f, y) = (5.65, 7.0, 0.607, 7.249109);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [[l / 2.0, 0, t]], "distance": 1}));
    run(&mut s, "solid.cylinder", json!({"base": [l / 2.0, y, t - 1.0], "radius": b, "height": h + 1.0, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[l / 2.0 + b, y, t]], "radius": f}));
    let foot = 2.0 * PI * f * f * ((1.0 - PI / 4.0) * b + (5.0 / 6.0 - PI / 4.0) * f);
    let want = l * w * t - l / 2.0 + PI * b * b * h + foot;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-7, "{got}, want {want}");
}

/// A foot round that runs over the plate's straight side by 0.002 mm, close to where its rounded
/// corner begins, builds as before: the plate, the boss and the whole foot round.
#[test]
fn a_foot_round_builds_that_only_just_runs_over_a_side_by_its_corner() {
    let (l, w, t, c) = (60.0, 36.0, 7.0, 6.0);
    let (b, h, f, x, y) = (3.5, 12.0, 1.0, 55.501771, 30.026214);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    run(&mut s, "solid.cylinder", json!({"base": [x, y, t - 1.0], "radius": b, "height": h + 1.0, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[x - b, y, t]], "radius": f}));
    let foot = 2.0 * PI * f * f * ((1.0 - PI / 4.0) * b + (5.0 / 6.0 - PI / 4.0) * f);
    let want = (l * w - (2.0 - PI / 2.0) * c * c) * t + PI * b * b * h + foot;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-7, "{got}, want {want}");
}

/// `plate-side-by-two-foot-rounds-0.73.0.sc`, saved by 0.73.0 with its side moved in by 0.3353 and
/// the rounded corners left behind: 8582.1314 for the 8552.8416 calculated here. It opens as saved
/// and says that it came out differently, and Undo shows the rebuilt plate. The block `Peg` drawn on
/// the moved side stays where it is.
#[test]
fn a_side_moved_wrong_by_0_73_0_opens_as_saved_and_is_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-side-by-two-foot-rounds-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    // The plate's volume, and the peg's volume and box.
    let measured = |s: &mut Session| {
        let bodies = run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().clone();
        let named = |name: &str| bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {bodies:?}")).clone();
        let (plate, peg) = (named("P"), named("Peg"));
        (
            plate["volume_mm3"].as_f64().unwrap(),
            peg["volume_mm3"].as_f64().unwrap(),
            ["min", "max"].map(|end| [0, 1, 2].map(|i| peg["bbox"][end][i].as_f64().unwrap())),
        )
    };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, peg, at) = measured(&mut s);
    assert!((saved - 8_582.131_421).abs() < 1e-5 && (peg - 0.4).abs() < 1e-9, "{saved}, {peg}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("Undo") && !said.contains("Peg came out"), "{said}");
    assert!((measured(&mut s).0 - saved).abs() < 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));

    let (l, w, t, c) = (42.6601, 39.4378, 4.4753, 11.3934);
    let boss = Boss { b: 5.409, h: 7.7191, f: 1.5729, x: 34.0127 - l / 2.0, y: 32.5423 - w / 2.0, chamfer: false };
    let bosses = [boss, Boss { y: -boss.y, ..boss }];
    // Only the corners on the moved side are rounded, and a hole goes through.
    let want = Plate { l, w, t, c, bosses: &bosses }.volume(-0.3353) + (2.0 - PI / 2.0) * c * c * t - PI * 2.9718 * 2.9718 * t;
    let (rebuilt, same, there) = measured(&mut s);
    assert!(rel(rebuilt, want) < 1e-7, "{rebuilt}, want {want}");
    assert!((same - peg).abs() < 1e-9, "{same}");
    assert!(at.iter().flatten().zip(there.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{there:?}, saved {at:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #41009, #41187: two designs saved by 0.72.1 and three saved by 0.73.0 with the wrong body open as
/// saved. The rebuild says what changed, and Undo shows it: a side moved right, or, where the move is
/// refused now, the side where it was (15096.218354 and 37108.665149, as
/// 0.73.0 makes those plates before the move). The last has the volume it should, 500 mm³ less, but
/// its foot round is left as a lip 0.1 mm out over the corner.
#[test]
fn moves_saved_wrong_open_as_saved_and_say_what_changed() {
    let foot = |b, f, x, y, chamfer| Boss { b, h: 8.0, f, x, y, chamfer };
    let one = [foot(6.754, 0.957, 14.915, 11.247, true)];
    let two = [foot(7.449, 0.453, 16.21, 5.714, false), foot(7.449, 0.453, 16.21, -5.714, false)];
    let moved = Plate { l: 46.52, w: 38.41, t: 6.88, c: 10.63, bosses: &one }.volume(-0.412);
    let unmoved = volume(&mut Plate { l: 49.14, w: 30.59, t: 6.29, c: 11.99, bosses: &two }.made());
    for (file, saved, says, rebuilt) in [
        ("plate-side-by-a-foot-chamfer-0.72.1.sc", 12_684.013_768, "came out differently", moved),
        ("plate-side-by-two-feet-refused-0.72.1.sc", 11_284.415_251, "can't be rebuilt in this version", unmoved),
        ("plate-side-by-a-foot-and-a-chamfered-bore-0.73.0.sc", 10_826.113_381, "came out differently", 10_819.670_985),
        ("plate-side-by-a-foot-at-a-narrow-corner-0.73.0.sc", 14_582.114_883, "can't be rebuilt in this version", 15_096.218_354),
        ("plate-side-by-a-foot-left-as-a-lip-0.73.0.sc", 36_608.665_166, "can't be rebuilt in this version", 37_108.665_149),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{file}: {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains(says) && said.contains("Undo"), "{file}: {said}");
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{file}, kept as saved: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(volume(&mut s), rebuilt) < 1e-7, "{file}: {} for {rebuilt}", volume(&mut s));
    }
}

/// #41440: a slot cuts through the plate's other corner before the side moves. That corner's round is
/// in two pieces, none a round between the two sides any more, and the slot is no round hole that is
/// filled for the move (#41724). The side moved without the round once the boss's foot round came
/// off for the move. It is refused, and the part stays as it was.
///
/// With a round hole there, the corner goes with the side and the hole stays where it is. The circles
/// of the corner and of the hole share a lens, and what the plate loses to the hole is that lens: the
/// volume grows by `t (w d - lens after + lens before)`, the corner's centre `d` further out after.
#[test]
fn a_side_takes_a_corner_that_a_hole_cuts_through_and_is_refused_beside_one_cut_by_a_slot() {
    let boss = Boss { b: 5.77, h: 11.63, f: 1.208, x: 20.453, y: 19.777, chamfer: false };
    let plate = Plate { l: 55.4, w: 53.7, t: 6.74, c: 8.01, bosses: &[boss] };
    let radius: f64 = 2.0;
    // the hole's centre from the corner's, along both sides
    let out = |past: f64| (plate.c - radius + past) * 0.5_f64.sqrt();
    let side = |d: f64| json!({"body": "P", "faces": [[plate.l / 2.0, 0, plate.t / 2.0]], "distance": d});
    let holed = |past: f64| {
        let mut s = plate.made();
        let (x, y) = (plate.l / 2.0 - plate.c + out(past), -plate.w / 2.0 + plate.c - out(past));
        run(&mut s, "solid.cylinder", json!({"base": [x, y, -1], "radius": radius, "height": plate.t + 2.0, "operation": "cut", "targets": ["P"]}));
        (s, x, y)
    };
    let lens = |past: f64, d: f64| {
        let (c, r) = (plate.c, radius);
        let apart = ((out(past) - d) * (out(past) - d) + out(past) * out(past)).sqrt();
        if apart <= c - r {
            return PI * r * r;
        }
        let half = |r: f64, other: f64| {
            let to = (apart * apart + r * r - other * other) / (2.0 * apart);
            r * r * (to / r).det_acos() - to * (r * r - to * to).sqrt()
        };
        half(c, r) + half(r, c)
    };
    for (past, d) in [(1.3, 0.5), (1.3, 0.263), (0.05, 0.5), (-0.05, 0.5)] {
        let (mut s, ..) = holed(past);
        run(&mut s, "solid.offset_face", side(d));
        let (got, want) = (volume(&mut s), plate.volume(d) - lens(past, d) * plate.t);
        assert!(rel(got, want) < 1e-7, "{past} past the round, by {d}: {got}, want {want}");
    }
    // the hole run on out of the corner: a slot open to the outside
    for d in [0.5, 0.263] {
        let (mut s, x, y) = holed(1.3);
        let (along, across) = (6.0 * 0.5_f64.sqrt(), radius * 0.5_f64.sqrt());
        let slot =
            [[x + across, y + across], [x + along + across, y - along + across], [x + along - across, y - along - across], [x - across, y - across]];
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Slot"}));
        run(&mut s, "sketch.line", json!({"points": slot, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Slot", "profiles": "all", "distance": plate.t, "operation": "cut", "targets": ["P"]}));
        let before = volume(&mut s);
        let said = s.execute("solid.offset_face", &side(d)).unwrap_err().to_string();
        assert!(said.contains("offset faces"), "a slot, by {d}: {said}");
        assert_eq!(volume(&mut s), before, "a slot, by {d}");
    }
}

/// #41440: a notch 3.24 high in the 101.3 x 69.72 x 5.28 plate's right side, which starts 0.3
/// before the corner round of 10.1 ends, so nothing of that round is left beside the side. The side
/// above the notch moves with the corner above it, and what lies below the notch stays, as with a
/// notch higher up: the volume grows by d · t · (69.72 - 13.04). 0.73.0 made the same.
#[test]
fn a_side_above_a_notch_that_ends_the_corner_round_moves_up_to_the_notch() {
    let (l, w, t, c) = (101.3, 69.72, 5.28, 10.1);
    let (x, y0, y1) = (98.127, 9.8, 13.04);
    // the round's line at y = 9.8 is short of the side by c - √(c² - 0.3²)
    let bulge = |u: f64| 0.5 * (u * (c * c - u * u).sqrt() + c * c * (u / c).det_asin());
    let notch = (l - x) * (y1 - c) + (l - c - x) * (c - y0) + bulge(c - y0);
    for d in [0.94, -0.82] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
        run(&mut s, "solid.box", json!({"corner": [x, y0, 0], "length": 12, "width": y1 - y0, "height": t, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[l, 40, t / 2.0]], "distance": d}));
        let corners = 2.0 * (1.0 - std::f64::consts::FRAC_PI_4) * c * c;
        let want = (l * w - corners - notch + d * (w - y1)) * t;
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-6, "by {d}: {got}, want {want}");
    }
}

/// #41440, #41611: a hole of 3.6 takes the end of the 74.74 x 45.72 x 8.02 plate's corner round, so
/// nothing of that round is left beside the right side, and a boss's foot round comes off for the
/// move. The round goes with the side all the same and the hole stays where it is: the part is the
/// plate drawn `d` longer, with that hole. By hand, 27350.7743 mm³: `t` times the outline less the
/// hole, slice by slice across the plate, and the boss with its foot round, which then stands wholly
/// on the plate. With the round left where it was it would be 11.5 mm³ less.
#[test]
fn a_side_beside_a_hole_that_ends_the_corner_round_moves_with_the_round() {
    let (l, w, t, d, c) = (74.74, 45.72, 8.02, 0.322, 7.5);
    let (x, y, r) = (73.457, 7.964, 3.6);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    let boss = Boss { b: 3.26, h: 7.98, f: 0.81, x: 70.435, y: 39.905, chamfer: false };
    boss.on_plate(&mut s, t);
    run(&mut s, "solid.cylinder", json!({"base": [x, y, -1], "radius": r, "height": t + 2.0, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": d}));
    let n = 200_000;
    let step = w / f64::from(n);
    let slice = |i: i32| {
        let at = (f64::from(i) + 0.5) * step;
        let into = (c - at).max(at - (w - c)).max(0.0);
        let end = l + d - c + (c * c - into * into).sqrt();
        let half = (r * r - (at - y) * (at - y)).max(0.0).sqrt();
        end - ((x + half).min(end) - (x - half)).max(0.0)
    };
    let plate = t * step * (0..n).map(slice).sum::<f64>();
    let Boss { b, h, f, .. } = boss;
    // Pappus: the square between the boss and the plate, less the quarter disc of the round
    let foot = 2.0 * PI * (f * f * (b + f / 2.0) - PI * f * f / 4.0 * (b + f - 4.0 * f / (3.0 * PI)));
    let want = plate + PI * b * b * h + foot;
    let got = volume(&mut s);
    assert!((want - 27_350.774_3).abs() < 1e-3, "{want}");
    assert!(rel(got, want) < 1e-7, "{got}, want {want}");
}

/// #41440 by Transform Face: a notch starts on the corner round of a plate's right side, so a scrap
/// of that round is left between the notch and the side, and no piece of it runs from side to side.
/// Moved in, the side went without the corner: the scrap was cut off at the new side, and what
/// lies below the notch stayed. It is refused, as a slot through the corner is, and the part stays
/// as it was.
#[test]
fn a_side_moved_in_beside_a_corner_a_notch_or_a_slot_cuts_through_is_refused() {
    let (l, w, t, c) = (75.0, 58.0, 7.0, 9.0);
    // each cut's outline, open past the right side
    let notch = [[71.75, 5.5], [87.0, 5.5], [87.0, 7.0], [71.75, 7.0]];
    let slot = [[73.3, 7.4], [87.8, -0.8], [85.0, -5.7], [70.5, 2.5]];
    let mut built = Vec::new();
    for (what, cut, moves) in [("notch", notch, &[-0.5, -1.5][..]), ("slot", slot, &[-0.5][..])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Cut"}));
        run(&mut s, "sketch.line", json!({"points": cut, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "profiles": "all", "distance": t, "operation": "cut", "targets": ["P"]}));
        let before = volume(&mut s);
        for d in moves {
            let side = json!({"body": "P", "face": [l, 0.55 * w, t / 2.0], "translate": [d, 0, 0]});
            let said = s.execute("solid.transform_face", &side);
            if said.is_ok() {
                built.push(format!("a {what}, by {d}: {}", volume(&mut s)));
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(volume(&mut s), before, "a {what}, by {d}");
        }
    }
    assert!(built.is_empty(), "{built:?}");
}

/// #41440 under a rounded rim: a slot along the move cuts through the corner round of a block whose
/// top is rounded too. The scrap of the round beside the side runs smoothly into the side and into
/// the top's corner, as a whole round does, so the side moved with it and left the rest of the
/// corner past the slot behind, by either command: the first block moved out 2 was short by
/// 2 · ∫ (44 + √(144 - (y - 32)²)) dy for y from 38 to 44, 616.44 mm³. No piece of the round is
/// left whole to follow, so the move is refused and the part stays as it was.
#[test]
fn a_side_under_a_rounded_rim_never_leaves_a_corner_cut_by_a_slot_behind() {
    // (length, width, height, corner round, top round, whether the bottom is rounded too, slot across y)
    let blocks = [(42.0, 44.0, 56.0, 12.0, 12.0, false, [36.0, 38.0]), (42.0, 44.0, 30.0, 8.0, 4.0, true, [38.0, 40.0])];
    let mut built = Vec::new();
    for (l, w, h, c, top, bottom, [y0, y1]) in blocks {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "body_name": "P"}));
        let upright = json!([[l, 0, h / 2.0], [l, w, h / 2.0], [0, 0, h / 2.0], [0, w, h / 2.0]]);
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": upright}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": top, "edges": [[l / 2.0, 0, h]]}));
        if bottom {
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": top, "edges": [[l / 2.0, 0, 0]]}));
        }
        let slot = json!({"corner": [l / 2.0, y0, -1], "length": l, "width": y1 - y0, "height": h + 2.0, "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.box", slot);
        let before = volume(&mut s);
        let at = [l, 0.4 * w, 0.45 * h];
        for d in [2.0, 0.322, -0.4, -1.5] {
            let offset = ("solid.offset_face", json!({"body": "P", "faces": [at], "distance": d}));
            let transform = ("solid.transform_face", json!({"body": "P", "face": at, "translate": [d, 0, 0]}));
            for (command, params) in [offset, transform] {
                if s.execute(command, &params).is_ok() {
                    built.push(format!("{command} by {d}: {:+.3}", volume(&mut s) - before));
                    run(&mut s, "edit.undo", json!({}));
                }
                assert_eq!(volume(&mut s), before, "{command} by {d}");
            }
        }
    }
    assert!(built.is_empty(), "{built:#?}");
}

/// A slot cut up into the bottom of a block rounded all round, away from its corners: it parts the
/// front and the back sides' bottom rounds, and no corner. The side moves with its rounds and
/// corners, by either command. The section across the block is 30 x 20 with four quarter rounds of
/// 2, so V = V0 + d (30 · 20 - (4 - π) · 2²).
#[test]
fn a_side_of_a_block_rounded_all_round_moves_beside_a_slot_that_spares_its_corners() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 4}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2}));
    run(&mut s, "solid.box", json!({"corner": [30, -1, -1], "length": 4, "width": 40, "height": 7, "operation": "cut", "targets": ["P"]}));
    let before = volume(&mut s);
    for d in [-1.0, 1.0, 8.0] {
        let offset = ("solid.offset_face", json!({"body": "P", "faces": [[40, 7, 5]], "distance": d}));
        let transform = ("solid.transform_face", json!({"body": "P", "face": [40, 7, 5], "translate": [d, 0, 0]}));
        for (command, params) in [offset, transform] {
            run(&mut s, command, params);
            let want = before + d * (600.0 - (4.0 - PI) * 4.0);
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-9, "{command} by {d}: {got}, want {want}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// A stub on the back of a block rounded all round, its top at 4: level with the far side of the
/// bottom rounds of 2. The side moves with its rounds, by either command, and the stub stays. The
/// section across the block is as above, so V = V0 + d (30 · 20 - (4 - π) · 2²).
#[test]
fn a_side_moves_beside_a_stub_whose_top_only_lies_level_with_its_round() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 4}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2}));
    run(&mut s, "solid.box", json!({"corner": [10, 29, 1], "length": 4, "width": 11, "height": 3, "operation": "join", "targets": ["P"]}));
    moves_by(&mut s, [40.0, 7.0, 5.0], &[-1.0, 1.0, 8.0], 600.0 - (4.0 - PI) * 4.0);
}

/// Two equal bosses in a row on a plate, rounded at their corners and tops: the rounds of their
/// tops lie on one cylinder. A side of the one moves with its rounds, by either command, and the
/// other stays. The section across a boss is 20 x 15 with two quarter rounds of 2, so
/// V = V0 + d (20 · 15 - 2 (1 - π / 4) · 2²).
#[test]
fn a_side_of_a_boss_moves_beside_an_equal_boss_in_line_with_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -10], "length": 80, "width": 100, "height": 10, "body_name": "P"}));
    for y in [0, 40] {
        run(&mut s, "solid.box", json!({"corner": [0, y, 0], "length": 20, "width": 20, "height": 15, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, y, 7], [20, y, 7], [20, y + 20, 7], [0, y + 20, 7]], "radius": 4}));
        run(&mut s, "solid.fillet", json!({"edges": [[10, y, 15]], "radius": 2}));
    }
    moves_by(&mut s, [20.0, 10.0, 7.0], &[-1.0, 1.0, 8.0], 300.0 - 2.0 * (4.0 - PI));
}

/// Moves the side of the one body at `at` along x by each of `ds`, by either command: the volume
/// grows by `section` for each millimetre.
fn moves_by(s: &mut Session, at: [f64; 3], ds: &[f64], section: f64) {
    let before = volume(s);
    let mut wrong = Vec::new();
    for &d in ds {
        let offset = ("solid.offset_face", json!({"body": "P", "faces": [at], "distance": d}));
        let transform = ("solid.transform_face", json!({"body": "P", "face": at, "translate": [d, 0, 0]}));
        for (command, params) in [offset, transform] {
            match s.execute(command, &params) {
                Ok(_) => {
                    let (got, want) = (volume(s), before + d * section);
                    if rel(got, want) >= 1e-9 {
                        wrong.push(format!("{command} by {d}: {got}, want {want}"));
                    }
                    run(s, "edit.undo", json!({}));
                }
                Err(e) => wrong.push(format!("{command} by {d}: {e}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
