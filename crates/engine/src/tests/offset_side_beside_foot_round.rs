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

/// #44924: `plate-side-by-two-feet-refused-0.72.1.sc` opens with P kept as 0.72.1 saved it, its side
/// moved, 11284.415251, as OffsetFace1 can't be rebuilt. Without that step the plate is as it was
/// before the move (the second of `a_side_that_would_leave_its_corner_behind_is_refused`). Deleted or
/// suppressed, the step leaves the kept body as it is: the reply says so and names Use Rebuilt Body,
/// as the window does. Saved and opened again, the open says so too. Use Rebuilt Body then shows the
/// plate before the move, and nothing is said of a kept body any more.
#[test]
fn a_plate_kept_as_saved_says_so_once_its_refused_step_is_taken_out() {
    let round = |y| Boss { b: 7.449, h: 8.0, f: 0.453, x: 16.21, y, chamfer: false };
    let unmoved = volume(&mut Plate { l: 49.14, w: 30.59, t: 6.29, c: 11.99, bosses: &[round(5.714), round(-5.714)] }.made());
    let saved = 11_284.415_251;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-side-by-two-feet-refused-0.72.1.sc");
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    let said = |reply: &Value| reply["warnings"].to_string();
    for (command, params) in
        [("timeline.delete", json!({"feature": "OffsetFace1"})), ("timeline.suppress", json!({"feature": "OffsetFace1", "suppressed": true}))]
    {
        let mut s = Session::default();
        let opened = said(&run(&mut s, "doc.open", json!({"path": path})));
        assert!(opened.contains("OffsetFace1 can't be rebuilt") && opened.contains("Use Rebuilt Body"), "{opened}");
        let taken_out = said(&run(&mut s, command, params));
        assert!(taken_out.contains("P is kept as it was saved") && taken_out.contains("timeline.use_rebuilt"), "{command}: {taken_out}");
        assert_eq!(s.take_ignored_edits(), ["P"], "{command}: the window is told");
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{command}: {}", volume(&mut s));
        run(&mut s, "file.save_as", json!({"path": again}));

        let mut s = Session::default();
        let opened = said(&run(&mut s, "doc.open", json!({"path": again})));
        assert!(opened.contains("The body as it was saved is kept") && opened.contains("Use Rebuilt Body"), "{command}, opened again: {opened}");
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{command}, opened again: {}", volume(&mut s));
        let used = run(&mut s, "timeline.use_rebuilt", json!({}));
        assert!(rel(volume(&mut s), unmoved) < 1e-7 && used.get("warnings").is_none(), "{command}: {} for {unmoved}, {used}", volume(&mut s));
        run(&mut s, "file.save_as", json!({"path": again}));
        let opened = run(&mut Session::default(), "doc.open", json!({"path": again}));
        assert!(opened.get("warnings").is_none(), "{command}, rebuilt: {opened}");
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

/// A block with a slot in its front side, a rib 6 wide and 10 high 2 from the slot, and what a round
/// of 3 at the rib's foot adds: the ball is wider than the strip, so it rests on the slot's edge.
struct RibBySlot {
    /// Which side of the rib the slot is on: 1 at +x, -1 at -x.
    side: f64,
}

const FOOT: f64 = 3.0;

impl RibBySlot {
    /// The part with the rib's wall and the slot's wall moved out from x 3 and 5 by `rib` and `slot`,
    /// and no round yet.
    fn drawn(&self, rib: f64, slot: f64) -> Session {
        let mut s = Session::default();
        let from = |a: f64, b: f64| if self.side > 0.0 { a } else { -b };
        run(&mut s, "solid.box", json!({"corner": [-40, -20, 0], "length": 80, "width": 20, "height": 24, "body_name": "P"}));
        let (near, far) = (5.0 + slot, 13.0);
        run(
            &mut s,
            "solid.box",
            json!({"corner": [from(near, far), -5, -1], "length": far - near, "width": 6, "height": 13, "operation": "cut", "targets": ["P"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [from(-3.0, 3.0 + rib), -1, 0], "length": 6.0 + rib, "width": 9, "height": 10, "operation": "join", "targets": ["P"]}),
        );
        s
    }

    fn round(&self, s: &mut Session, rib: f64) {
        run(s, "solid.fillet", json!({"body": "P", "radius": FOOT, "edges": [[self.side * (3.0 + rib), 0, 5]]}));
    }

    /// The volume with the walls moved so and the round made: the strip under the ball that touches
    /// the rib and passes through the slot's edge, `w` from it, times the rib's height.
    fn volume(rib: f64, slot: f64) -> f64 {
        let (r, w) = (FOOT, 2.0 + slot - rib);
        let (u, h) = (r - w, (r * r - (r - w) * (r - w)).sqrt());
        let under = 0.25 * PI * r * r - 0.5 * (u * h + r * r * (u / r).det_asin());
        80.0 * 20.0 * 24.0 - (8.0 - slot) * 5.0 * 12.0 + (6.0 + rib) * 8.0 * 10.0 + 10.0 * (w * h - under)
    }
}

/// #42589: a round that rests on a slot's edge can't follow a face it depends on: the rib's wall, the
/// slot's wall or the face the rib stands on. Moved, it was left as it was, cut or carried, with no
/// message (38446.802 for 38451.333 mm³ with the rib's wall out by 0.5). The move is refused, saying
/// what to do, and that gives the part by hand.
#[test]
fn a_face_beside_a_round_resting_on_a_slot_s_edge_is_refused_and_moves_before_the_round() {
    for side in [1.0, -1.0] {
        let part = RibBySlot { side };
        let mut s = part.drawn(0.0, 0.0);
        part.round(&mut s, 0.0);
        let before = volume(&mut s);
        assert!(rel(before, RibBySlot::volume(0.0, 0.0)) < 1e-9, "side {side}: {before}");
        let (rib, slot, floor) = (json!([side * 3.0, 7, 5]), json!([side * 5.0, -4, 5]), json!([-side * 30.0, 0, 12]));
        for by in [0.5, -0.5] {
            for (face, way) in [(&rib, [side * by, 0.0, 0.0]), (&slot, [side * by, 0.0, 0.0]), (&floor, [0.0, by, 0.0])] {
                for (command, params) in [
                    ("solid.offset_face", json!({"body": "P", "faces": [face], "distance": by})),
                    ("solid.transform_face", json!({"body": "P", "face": face, "translate": way})),
                ] {
                    let e = s.execute(command, &params).unwrap_err().to_string();
                    assert!(e.contains("move the face first, then make the fillet"), "{command} {params}: {e}");
                    assert!(rel(volume(&mut s), before) < 1e-12, "{command} {params}: unchanged");
                }
            }
        }
        for (rib_by, slot_by) in [(0.5, 0.0), (-0.5, 0.0), (0.0, 0.5), (0.0, -0.5)] {
            let mut s = part.drawn(0.0, 0.0);
            let (face, by) = if rib_by == 0.0 { (&slot, slot_by) } else { (&rib, rib_by) };
            run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [face], "distance": by}));
            part.round(&mut s, rib_by);
            let (got, want) = (volume(&mut s), RibBySlot::volume(rib_by, slot_by));
            assert!(rel(got, want) < 1e-9, "side {side}, {rib_by} {slot_by}: {got}, want {want}");
        }
    }
}

/// The same with Replace Face, which moves the wall onto a plane as Offset Face or Transform Face does.
/// The wall on the other side still moves. A wall that lies on the plane already is not moved.
#[test]
fn a_wall_replaced_beside_a_round_on_an_edge_is_refused_and_replaced_before_the_round() {
    for side in [1.0, -1.0] {
        let part = RibBySlot { side };
        let mut s = part.drawn(0.0, 0.0);
        part.round(&mut s, 0.0);
        let before = volume(&mut s);
        let (wall, other) = ([side * 3.0, 7.0, 5.0], [-side * 3.0, 7.0, 5.0]);
        let onto = |faces: &[[f64; 3]], x: f64, lean: f64| json!({"body": "P", "faces": faces, "target": {"origin": [side * x, 0, 0], "normal": [side, lean, 0]}});
        for params in [onto(&[wall], 3.5, 0.0), onto(&[wall], 2.5, 0.0), onto(&[wall], 3.3, 0.05), onto(&[wall], 3.3, -0.05)] {
            let e = s.execute("solid.replace_face", &params).unwrap_err().to_string();
            assert!(e.contains("move the face first, then make the fillet"), "{params}: {e}");
            assert!(rel(volume(&mut s), before) < 1e-12, "{params}: unchanged");
        }
        // picked with a wall that moves first
        let x = if side > 0.0 { -3.0 } else { -2.5 };
        run(&mut s, "solid.box", json!({"corner": [x, -1, 14], "length": 5.5, "width": 9, "height": 8, "operation": "join", "targets": ["P"]}));
        let (more, first) = (volume(&mut s), [side * 2.5, 7.0, 18.0]);
        let e = s.execute("solid.replace_face", &onto(&[first, wall], 3.5, 0.0)).unwrap_err().to_string();
        assert!(e.contains("move the face first, then make the fillet"), "side {side}, second: {e}");
        run(&mut s, "solid.replace_face", onto(&[first], 3.5, 0.0));
        let got = volume(&mut s);
        assert!(rel(got, more + 8.0 * 8.0) < 1e-9, "side {side}, the first wall alone: {got}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.replace_face", onto(&[wall], 3.0, 0.0));
        assert!(rel(volume(&mut s), before) < 1e-12, "side {side}: the wall lies there already");
        run(&mut s, "solid.replace_face", onto(&[other], -3.5, 0.0));
        let got = volume(&mut s);
        assert!(rel(got, before + 0.5 * 8.0 * 10.0) < 1e-9, "side {side}, the other wall: {got}");

        let mut s = part.drawn(0.0, 0.0);
        run(&mut s, "solid.replace_face", onto(&[wall], 3.5, 0.0));
        part.round(&mut s, 0.5);
        let (got, want) = (volume(&mut s), RibBySlot::volume(0.5, 0.0));
        assert!(rel(got, want) < 1e-9, "side {side}, replaced first: {got}, want {want}");
    }
}

/// The same with a fillet that is stored as a spline, only close to a cylinder: with the rib's wall out
/// by 0.429 the round stayed where it was, 38726.919 for 38736.498 mm³, with no message. The preview is
/// refused with the same words.
#[test]
// The radius 2.718 is a measured case, not a rough e.
#[allow(clippy::approx_constant)]
fn a_wall_beside_a_spline_round_on_an_edge_is_refused_in_the_preview_too() {
    for ([x, y], [l, w, h], top, radius, by) in [
        ([-7.059, -9.721], [1.58, 10.721, 12.066], 9.587, 2.718, 0.429),
        ([-13.09, -6.715], [7.872, 7.715, 16.355], 13.54, 2.823, -0.293),
        ([-8.459, -5.588], [3.758, 6.588, 14.625], 10.863, 3.697, 0.17),
        ([-8.459, -5.588], [3.757999999999999, 6.588, 14.625], 10.863, 3.697, 0.17),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-40, -20, 0], "length": 80, "width": 20, "height": 24, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [x, y, -1], "length": l, "width": w, "height": h, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.box", json!({"corner": [-3, -1, 0], "length": 6, "width": 9, "height": top, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[-3, 0, top / 2.0]], "radius": radius}));
        let before = volume(&mut s);
        let wall = [-3.0, 7.0, top / 2.0];
        for (command, params) in [
            ("solid.offset_face", json!({"body": "P", "faces": [wall], "distance": by})),
            ("solid.transform_face", json!({"body": "P", "face": wall, "translate": [-by, 0.0, 0.0]})),
        ] {
            let shown = s.preview(&[(command.to_owned(), params.clone())]).err().map(|e| e.to_string()).unwrap_or_default();
            let made = s.execute(command, &params).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(made.contains("move the face first, then make the fillet"), "{command} {radius}: {made}, {}", volume(&mut s));
            assert!(shown.contains("move the face first, then make the fillet"), "{command} {radius}, preview: {shown}");
            assert!(rel(volume(&mut s), before) < 1e-12, "{command} {radius}: unchanged");
        }
    }
}

/// Faces the round does not depend on still move beside it, and so does a wall beside an arc of the
/// same shape that was drawn: it is no round, and stays where it was drawn.
#[test]
fn faces_a_round_on_a_slot_s_edge_does_not_depend_on_still_move() {
    let part = RibBySlot { side: 1.0 };
    let mut s = part.drawn(0.0, 0.0);
    part.round(&mut s, 0.0);
    let v = RibBySlot::volume(0.0, 0.0);
    // the rib's far wall, the rib's front, the slot's far wall and the block's back
    for (face, area) in [([-3.0, 7.0, 5.0], 80.0), ([0.0, 8.0, 5.0], 60.0), ([13.0, -4.0, 5.0], 60.0), ([30.0, -20.0, 5.0], 80.0 * 24.0)] {
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [face], "distance": 0.5}));
        let got = volume(&mut s);
        assert!(rel(got, v + 0.5 * area) < 1e-9, "{face:?}: {got}, want {}", v + 0.5 * area);
        run(&mut s, "edit.undo", json!({}));
    }

    // by hand: the slab the wall moves over, less the arc's part of it
    let mut s = part.drawn(0.0, 0.0);
    let h = (FOOT * FOOT - 1.0).sqrt();
    run(&mut s, "sketch.create", json!({"name": "A", "plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[3.0, h], [3, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 0], [5, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [6.0, h], "start": [5, 0], "end": [3.0, h], "clockwise": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 10, "operation": "join", "targets": ["P"]}));
    let before = volume(&mut s);
    assert!(rel(before, v) < 1e-9, "drawn {before}, want {v}");
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[3, 7, 5]], "distance": 0.5}));
    let g = |u: f64| 0.5 * (u * (FOOT * FOOT - u * u).sqrt() + FOOT * FOOT * (u / FOOT).det_asin());
    let arc = 0.5 * h - (g(FOOT) - g(FOOT - 0.5));
    let want = v + 0.5 * 80.0 - 10.0 * arc;
    assert!(rel(volume(&mut s), want) < 1e-9, "{}, want {want}", volume(&mut s));
}

/// `offset-beside-round-on-edge-0.75.0.sc`, saved by SolidCraft 0.75.0, is that part with the rib's
/// wall moved out by 0.5 after the round was made. It opens as it was saved, with a note, and Undo
/// shows the step refused, with what to do instead.
#[test]
fn a_wall_moved_beside_a_round_on_an_edge_by_0_75_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-beside-round-on-edge-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 38_446.802_313_230_44;
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    assert!(matches!(errors.as_slice(), [one] if one.contains("move the face first")), "{errors:?}");
}

/// #42589: a fillet that a cut ended later looks the same as one that rests on an edge, and the face
/// that cut it still moves. A 40 x 24 pocket with corners of 6 in a 60 x 40 x 10 plate, opened by a
/// slot 16 wide, wider than what is left of the pocket's end between the corners. The pocket's side
/// beside such a corner was moved wrong, without the corner, and is refused.
#[test]
fn the_side_of_a_slot_that_cut_into_a_pocket_s_corners_still_moves() {
    let slot = json!({"body": "P", "faces": [[25, 8, 5]]});
    // by hand: the slot past the pocket, from y -8 to 8 + d
    let made = |d: f64| {
        let r = 6.0_f64;
        let past = |y: f64| {
            let u = y - 6.0;
            16.0 * u - 0.5 * (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin())
        };
        let pocket = 40.0 * 24.0 - (4.0 - PI) * r * r;
        10.0 * (60.0 * 40.0 - pocket - 10.0 * 12.0 - past(8.0) - past(8.0 + d))
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -12, -1], "length": 40, "width": 24, "height": 12, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[-20, -12, 5], [-20, 12, 5], [20, -12, 5], [20, 12, 5]], "radius": 6}));
    run(&mut s, "solid.box", json!({"corner": [0, -8, -1], "length": 31, "width": 16, "height": 12, "operation": "cut", "targets": ["P"]}));
    let before = volume(&mut s);
    assert!(rel(before, made(0.0)) < 1e-9, "{before}, want {}", made(0.0));
    for d in [0.5, -0.5] {
        for (command, more) in [
            ("solid.offset_face", json!({"distance": -d})),
            ("solid.replace_face", json!({"target": {"origin": [25, 8.0 + d, 5], "normal": [0, -1, 0]}})),
        ] {
            let mut params = slot.clone();
            params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            run(&mut s, command, params);
            let got = volume(&mut s);
            assert!(rel(got, made(d)) < 1e-9, "{command} by {d}: {got}, want {}", made(d));
            run(&mut s, "edit.undo", json!({}));
        }
        run(&mut s, "solid.transform_face", json!({"body": "P", "face": [25, 8, 5], "translate": [0, d, 0]}));
        let got = volume(&mut s);
        assert!(rel(got, made(d)) < 1e-9, "transformed by {d}: {got}, want {}", made(d));
        run(&mut s, "edit.undo", json!({}));
        let side = json!({"body": "P", "faces": [[0, 12, 5]], "distance": d});
        let e = s.execute("solid.offset_face", &side).unwrap_err().to_string();
        assert!(e.contains("move the face first, then make the fillet"), "the pocket's side by {d}: {e}");
    }
}

/// A block with a wall 8 thick and 12 high at x 0 and a round of 4 at its foot, whose floor a cut took
/// away from x 2 on, with part of the round.
struct CutFoot;

impl CutFoot {
    const BLOCK: [&str; 2] = [
        r#"{"corner": [-8, 0, -10], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "P"}"#,
        r#"{"corner": [-8, 0, 0], "length": 8, "width": 20, "height": 12, "operation": "join", "targets": ["P"]}"#,
    ];

    fn block(s: &mut Session) {
        for corner in Self::BLOCK {
            run(s, "solid.box", serde_json::from_str(corner).unwrap());
        }
        run(s, "solid.fillet", json!({"body": "P", "edges": [[0, 10, 0]], "radius": 4}));
    }

    /// The box that cuts, as a body of its own (`T`) or straight out of the block.
    fn tool(s: &mut Session, own: bool) {
        let mut params = json!({"corner": [2, -1, -11], "length": 21, "width": 22, "height": 30});
        let how = if own { json!({"operation": "new", "body_name": "T"}) } else { json!({"operation": "cut", "targets": ["P"]}) };
        params.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
        run(s, "solid.box", params);
    }

    /// The volume by hand with the cut from x `c`.
    fn volume(c: f64) -> f64 {
        let r = 4.0_f64;
        let g = |u: f64| 0.5 * (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin());
        20.0 * ((8.0 + c) * 10.0 + 8.0 * 12.0 + r * c - (g(r) - g(r - c)))
    }
}

/// The same with a cut along a foot fillet that takes the whole floor beside it: by a box, and by a
/// body older than the fillet that is taken off with Combine, so that its faces are older too. Saved
/// and opened again, the faces move the same.
#[test]
fn the_face_of_a_cut_along_a_foot_fillet_still_moves() {
    let dir = std::env::temp_dir().join(format!("solidcraft-cut-foot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for combined in [false, true] {
        let mut s = Session::default();
        if combined {
            CutFoot::tool(&mut s, true);
        }
        CutFoot::block(&mut s);
        if combined {
            run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "cut"}));
        } else {
            CutFoot::tool(&mut s, false);
        }
        let before = volume(&mut s);
        assert!(rel(before, CutFoot::volume(2.0)) < 1e-9, "combined {combined}: {before}, want {}", CutFoot::volume(2.0));
        let path = dir.join(format!("{combined}.sc"));
        run(&mut s, "file.save", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        for (which, s) in [("made", &mut s), ("opened", &mut opened)] {
            for d in [0.5, -0.5] {
                run(s, "solid.offset_face", json!({"body": "P", "faces": [[2, 10, -5]], "distance": d}));
                let got = volume(s);
                assert!(rel(got, CutFoot::volume(2.0 + d)) < 1e-9, "{which}, combined {combined}, by {d}: {got}, want {}", CutFoot::volume(2.0 + d));
                run(s, "edit.undo", json!({}));
                let wall = json!({"body": "P", "faces": [[0, 10, 8]], "distance": d});
                let e = s.execute("solid.offset_face", &wall).unwrap_err().to_string();
                assert!(e.contains("move the face first, then make the fillet"), "{which}, combined {combined}, the wall by {d}: {e}");
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A round that rests on an older face's edge stays refused with other features after it: a face moved
/// elsewhere, a hole, a sketch.
#[test]
fn a_round_on_a_slot_s_edge_is_refused_with_features_after_it_too() {
    let part = RibBySlot { side: 1.0 };
    let mut s = part.drawn(0.0, 0.0);
    part.round(&mut s, 0.0);
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[-3, 7, 5]], "distance": 0.5}));
    run(&mut s, "solid.cylinder", json!({"base": [-30, -10, -1], "radius": 2, "height": 30, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "sketch.create", json!({"name": "A", "plane": "XY"}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    for by in [0.5, -0.5] {
        let e = s.execute("solid.offset_face", &json!({"body": "P", "faces": [[5, -4, 5]], "distance": by})).unwrap_err().to_string();
        assert!(e.contains("move the face first, then make the fillet"), "by {by}: {e}");
        assert!(rel(volume(&mut s), before) < 1e-12, "by {by}: unchanged");
    }
}

/// #42589: the same where a pattern or a mirror repeats the move: the wall of a later copy has the round
/// that rests on an edge, and a copy before it has changed the body already. With the round at the third
/// of three ribs 87486.802 mm³ came out for 87491.333, with no message. Without a round, and with the
/// round made last, the volumes are those by hand.
#[test]
fn a_repeated_move_is_refused_where_a_later_copy_leaves_a_round_on_an_edge() {
    let wide = |s: &mut Session, corner: [f64; 3], to: [f64; 3], op: &str| {
        let [l, w, h] = [0, 1, 2].map(|i| to[i] - corner[i]);
        let mut params = json!({"corner": corner, "length": l, "width": w, "height": h, "operation": op});
        params[if op == "new" { "body_name" } else { "targets" }] = if op == "new" { json!("P") } else { json!(["P"]) };
        run(s, "solid.box", params);
    };
    // Ribs at x 0, 50, 100 and 150; beside the one at `at`, on side `side`, a slot 2 mm away.
    let drawn = |slot: Option<(f64, f64)>| {
        let mut s = Session::default();
        wide(&mut s, [-40.0, -20.0, 0.0], [190.0, 0.0, 24.0], "new");
        for x in [0.0, 50.0, 100.0, 150.0] {
            wide(&mut s, [x - 3.0, -1.0, 0.0], [x + 3.0, 8.0, 10.0], "join");
        }
        if let Some((at, side)) = slot {
            let x = if side > 0.0 { at + 5.0 } else { at - 13.0 };
            wide(&mut s, [x, -5.0, -1.0], [x + 8.0, 1.0, 12.0], "cut");
        }
        s
    };
    let round = |s: &mut Session, at: f64, side: f64, out: f64| {
        run(s, "solid.fillet", json!({"body": "P", "radius": FOOT, "edges": [[at + side * (3.0 + out), 0, 5]]}));
    };
    let plain = 230.0 * 20.0 * 24.0 + 4.0 * 6.0 * 8.0 * 10.0;
    // The slot and the round beside a rib whose wall is out by `out`.
    let beside = |out: f64| RibBySlot::volume(out, 0.0) - (80.0 * 20.0 * 24.0 + (6.0 + out) * 8.0 * 10.0);
    for transform in [false, true] {
        let out = |s: &mut Session, name: &str, x: f64| {
            let face = json!([x + 3.0, 7, 5]);
            if transform {
                run(s, "solid.transform_face", json!({"body": "P", "face": face, "translate": [0.5, 0, 0], "name": name}));
            } else {
                run(s, "solid.offset_face", json!({"body": "P", "faces": [face], "distance": 0.5, "name": name}));
            }
        };
        let pattern = json!({"features": ["Out"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 50});
        let mirror = json!({"features": ["Out", "Out too"], "plane": {"origin": [75, 0, 0], "normal": [1, 0, 0]}});
        // (what repeats it, the moves it repeats, the ribs and sides of the later copies, all walls out)
        for (command, params, moves, later, walls) in [
            ("solid.pattern.rectangular", &pattern, &[("Out", 0.0)][..], [(50.0, 1.0), (100.0, 1.0)], 3.0),
            ("solid.mirror", &mirror, &[("Out", 0.0), ("Out too", 50.0)][..], [(150.0, -1.0), (100.0, -1.0)], 4.0),
        ] {
            let case = format!("{command}, transform {transform}");
            let mut s = drawn(None);
            for (name, x) in moves {
                out(&mut s, name, *x);
            }
            run(&mut s, command, params.clone());
            let (got, want) = (volume(&mut s), plain + walls * 0.5 * 80.0);
            assert!(rel(got, want) < 1e-9, "{case}, no round: {got}, want {want}");
            for (at, side) in later {
                let mut s = drawn(Some((at, side)));
                round(&mut s, at, side, 0.0);
                for (name, x) in moves {
                    out(&mut s, name, *x);
                }
                let before = volume(&mut s);
                let e = s.execute(command, params).unwrap_err().to_string();
                assert!(e.contains("move the face first, then make the fillet"), "{case}, round at {at}: {e}");
                assert!(rel(volume(&mut s), before) < 1e-12, "{case}, round at {at}: unchanged");

                let mut s = drawn(Some((at, side)));
                for (name, x) in moves {
                    out(&mut s, name, *x);
                }
                run(&mut s, command, params.clone());
                round(&mut s, at, side, 0.5);
                let got = volume(&mut s);
                let want = want + beside(0.5);
                assert!(rel(got, want) < 1e-9, "{case}, round at {at} made last: {got}, want {want}");
            }
        }
    }
}

/// #42589: a fillet that a pattern or a mirror repeats has copies named by their place, not after
/// the edge they round. A move the same pattern repeats, or a later one, is refused at the copy
/// whose round rests on a slot's edge, and is as it was where nothing is beside it.
#[test]
fn a_repeated_fillet_and_move_are_refused_where_the_copied_round_rests_on_an_edge() {
    // The rib at x 0 has room; the slot beside the one at x 50 starts 2 mm from it.
    let drawn = |slot: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-40, -20, 0], "length": 130, "width": 20, "height": 24, "body_name": "P"}));
        for x in [0.0, 50.0] {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [x - 3.0, -1, 0], "length": 6, "width": 9, "height": 10, "operation": "join", "targets": ["P"]}),
            );
        }
        if slot {
            run(&mut s, "solid.box", json!({"corner": [55, -5, -1], "length": 8, "width": 6, "height": 13, "operation": "cut", "targets": ["P"]}));
        }
        s
    };
    let round = |s: &mut Session, x: f64, name: &str| {
        run(s, "solid.fillet", json!({"body": "P", "radius": FOOT, "edges": [[x + 3.0, 0, 5]], "name": name}));
    };
    let ribs = 130.0 * 20.0 * 24.0 + 2.0 * 6.0 * 8.0 * 10.0;
    let foot = (1.0 - std::f64::consts::FRAC_PI_4) * FOOT * FOOT * 10.0;
    for transform in [false, true] {
        let out = |s: &mut Session, x: f64| {
            let face = json!([x + 3.0, 7, 5]);
            if transform {
                run(s, "solid.transform_face", json!({"body": "P", "face": face, "translate": [0.5, 0, 0], "name": "Out"}));
            } else {
                run(s, "solid.offset_face", json!({"body": "P", "faces": [face], "distance": 0.5, "name": "Out"}));
            }
        };
        let pattern = |names: &[&str]| json!({"features": names, "dir1": [1, 0, 0], "count1": 2, "spacing1": 50});
        for together in [true, false] {
            let case = format!("transform {transform}, together {together}");
            for slot in [false, true] {
                let mut s = drawn(slot);
                round(&mut s, 0.0, "Foot");
                if !together {
                    run(&mut s, "solid.pattern.rectangular", pattern(&["Foot"]));
                }
                out(&mut s, 0.0);
                let before = volume(&mut s);
                let last = if together { pattern(&["Foot", "Out"]) } else { pattern(&["Out"]) };
                let made = s.execute("solid.pattern.rectangular", &last);
                if slot {
                    let e = made.unwrap_err().to_string();
                    assert!(e.contains("move the face first, then make the fillet"), "{case}: {e}");
                    assert!(rel(volume(&mut s), before) < 1e-12, "{case}: unchanged");
                } else {
                    made.unwrap();
                    let (got, want) = (volume(&mut s), ribs + 2.0 * (0.5 * 8.0 * 10.0 + foot));
                    assert!(rel(got, want) < 1e-9, "{case}, no slot: {got}, want {want}");
                }
            }
        }
    }
}

/// #42589: a pattern that repeats a fillet and two moves asks at each of them. At the first rib the
/// slot lies above the fillet, so both its walls move there; at the copy it lies beside it, and the
/// copied round rests on the edge of the near one.
#[test]
fn a_repeated_fillet_and_two_moves_are_refused_where_the_wall_that_holds_the_round_moves() {
    let drawn = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-40, -20, 0], "length": 130, "width": 20, "height": 24, "body_name": "P"}));
        for x in [0.0, 50.0] {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [x - 3.0, -1, 0], "length": 6, "width": 9, "height": 10, "operation": "join", "targets": ["P"]}),
            );
        }
        for (x, z) in [(5, 11), (55, -1)] {
            run(&mut s, "solid.box", json!({"corner": [x, -5, z], "length": 8, "width": 6, "height": 15 - z, "operation": "cut", "targets": ["P"]}));
        }
        s
    };
    let foot = |s: &mut Session, x: f64| run(s, "solid.fillet", json!({"body": "P", "radius": FOOT, "edges": [[x + 3.0, 0, 5]], "name": "Foot"}));
    let walls = |s: &mut Session| {
        run(s, "solid.offset_face", json!({"body": "P", "faces": [[5, -3, 13]], "distance": 0.2, "name": "Near"}));
        run(s, "solid.offset_face", json!({"body": "P", "faces": [[13, -3, 13]], "distance": 0.2, "name": "Far"}));
    };
    let pattern = |names: &[&str]| json!({"features": names, "dir1": [1, 0, 0], "count1": 2, "spacing1": 50});
    let mut s = drawn();
    foot(&mut s, 0.0);
    walls(&mut s);
    let before = volume(&mut s);
    let e = s.execute("solid.pattern.rectangular", &pattern(&["Foot", "Near", "Far"])).unwrap_err().to_string();
    assert!(e.contains("move the face first, then make the fillet"), "{e}");
    assert!(rel(volume(&mut s), before) < 1e-12, "unchanged");

    let mut s = drawn();
    walls(&mut s);
    run(&mut s, "solid.pattern.rectangular", pattern(&["Near", "Far"]));
    foot(&mut s, 0.0);
    foot(&mut s, 50.0);
    // The strip is 2.2 mm wide: the ball touches the rib and runs over the strip's edge.
    let (r, strip) = (FOOT, 2.2);
    let up = (r * r - (r - strip) * (r - strip)).sqrt();
    let under = |x: f64| (x * (r * r - x * x).max(0.0).sqrt() + r * r * (x / r).det_asin()) / 2.0;
    let held = up * strip - (under(strip - r) - under(-r));
    let free = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let want = 130.0 * 20.0 * 24.0 + 2.0 * 6.0 * 8.0 * 10.0 - 7.6 * 5.0 * (4.0 + 15.0) + (held + free) * 10.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "{got}, want {want}");
}

/// A corner round whole at the one end and cut right through further along: a slit from the front
/// ends the round's face low down, and a slot behind the front parts the rest of the round from the
/// side. The side takes all of its corner along or stays, by either command: V = V0 + d A, with A
/// the section across the block past the cuts. The block is 42 x 44 x 30 with upright rounds of 8
/// and top rounds of 4, the slit 4 deep and 2 high, the slot from y = 3 to 4 above the slit, under
/// a top round that takes 4 - √(16 - (4 - y)²) off its height. Without the top rounds only Offset
/// Face is asked: Transform Face moves such a side by itself.
#[test]
fn a_corner_whole_at_one_end_and_cut_through_at_the_other_is_not_left_behind() {
    let under_rim = 4.0 - (15f64.sqrt() / 2.0 + 8.0 * 0.25f64.det_asin());
    let rims = 2.0 * (4.0 - PI) * 4.0;
    // (whether the top is rounded, whether the part lies upside down, the slot's first y)
    let parts = [
        (true, false, 3.0, 1320.0 - rims - 8.0 - (19.0 - under_rim)),
        (false, false, 3.0, 1320.0 - 8.0 - 19.0),
        (false, true, 3.0, 1320.0 - 8.0 - 19.0),
        (false, false, 1.0, 1320.0 - 8.0 - 57.0),
        (false, true, 1.0, 1320.0 - 8.0 - 57.0),
    ];
    let mut wrong = Vec::new();
    for (rim, turned, y, section) in parts {
        let z = |from: f64, high: f64| if turned { 30.0 - from - high } else { from };
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 42, "width": 44, "height": 30, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8, "edges": [[42, 0, 15], [42, 44, 15], [0, 0, 15], [0, 44, 15]]}));
        if rim {
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": 4, "edges": [[21, 0, 30]]}));
        }
        let slit = json!({"corner": [-1, -1, z(9.0, 2.0)], "length": 44, "width": 5, "height": 2, "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.box", slit);
        let slot = json!({"corner": [21, y, z(9.0, 22.0)], "length": 22, "width": 4.0 - y, "height": 22, "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.box", slot);
        let before = volume(&mut s);
        let at = [42.0, 22.0, 15.0];
        for d in [2.0, 0.322, -0.4] {
            let offset = ("solid.offset_face", json!({"body": "P", "faces": [at], "distance": d}));
            let transform = ("solid.transform_face", json!({"body": "P", "face": at, "translate": [d, 0, 0]}));
            for (command, params) in [offset, transform].into_iter().take(if rim { 2 } else { 1 }) {
                let label = format!("rim {rim}, turned {turned}, slot from {y}: {command} by {d}");
                if s.execute(command, &params).is_ok() {
                    let (got, want) = (volume(&mut s), before + d * section);
                    if rel(got, want) >= 1e-9 {
                        wrong.push(format!("{label}: {got}, want {want}"));
                    }
                    run(&mut s, "edit.undo", json!({}));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A slit that ends inside the block: the front stays one face beside the whole round low down and
/// beside the rest of the round a slot has parted from the side above. The whole piece does not
/// speak for that rest, so the side takes all of its corner along or stays: V = V0 + d A, with A the
/// section of what the side ends. Without the top rounds only Offset Face is asked: Transform Face
/// moves such a side by itself. The same goes for the patch where a corner meets the top rounds, and
/// for the end of a pin that a groove round it parts from the corner. A side that a groove ends
/// moves, and the side set back behind the groove stays with its round. One move is left out, as main
/// builds it wrong too: the tab's side moved in goes without its round. The block is 42 x 44 x 30 with
/// upright rounds of 8, and top rounds of 4 (or 2) in the parts that say so, the slit 4 deep and 2 high,
/// the slot above it to y = 4.
#[test]
fn a_corner_whole_below_a_slit_does_not_clear_the_rest_of_it_above() {
    let under_rim = 4.0 - (15f64.sqrt() / 2.0 + 8.0 * 0.25f64.det_asin());
    let rims = 2.0 * (4.0 - PI) * 4.0;
    let slit = ([21.0, -1.0, 9.0], [22.0, 5.0, 2.0]);
    let slot = |y: f64| ([21.0, y, 9.0], [22.0, 4.0 - y, 22.0]);
    // a slit from `low` to `high` and a slot above it, both within the height of the top round, and
    // what they take of the section: the area under an arc of 4 from 0 to t is g(t)
    let g = |t: f64| t / 2.0 * (16.0 - t * t).sqrt() + 8.0 * (t / 4.0).det_asin();
    let g_2 = |t: f64| t / 2.0 * (4.0 - t * t).sqrt() + 2.0 * (t / 2.0).det_asin();
    let in_rim = |low: f64, high: f64| vec![([21.0, -1.0, low], [22.0, 5.0, high - low]), ([21.0, 3.0, low], [22.0, 1.0, 31.0 - low])];
    let taken = |low: f64, high: f64| g(high - 26.0) - g(low - 26.0) + g(1.0) - (high - 26.0);
    // (the name, whether the top is rounded, the cuts, a point of the side, the section it ends)
    let parts = [
        ("patch, slit at 26.5", true, in_rim(26.5, 27.0), [42.0, 22.0, 15.0], 1320.0 - rims - taken(26.5, 27.0)),
        ("patch, slit at 27", true, in_rim(27.0, 28.0), [42.0, 22.0, 15.0], 1320.0 - rims - taken(27.0, 28.0)),
        // the same with a top round of 2
        (
            "patch of 2",
            true,
            vec![([21.0, -1.0, 28.5], [22.0, 5.0, 0.5]), ([21.0, 1.0, 28.5], [22.0, 1.0, 2.5])],
            [42.0, 22.0, 15.0],
            1320.0 - rims / 4.0 - (2.0 * g_2(1.0) - g_2(0.5)),
        ),
        // a groove round a pin along the side's normal, 6 deep, the pin's end a piece of the corner
        ("pin of 1", true, vec![], [42.0, 22.0, 15.0], 1320.0 - rims - PI * 3.0),
        ("pin of 2.5", true, vec![], [42.0, 22.0, 15.0], 1320.0 - rims - PI * 2.75),
        ("slot from 3", false, vec![slit, slot(3.0)], [42.0, 22.0, 15.0], 1320.0 - 8.0 - 19.0),
        ("slot from 1", false, vec![slit, slot(1.0)], [42.0, 22.0, 15.0], 1320.0 - 8.0 - 57.0),
        ("rounded top", true, vec![slit, slot(3.0)], [42.0, 22.0, 15.0], 1320.0 - rims - 8.0 - (19.0 - under_rim)),
        // a prong between the slot and a notch in the front, which touches neither side
        ("prong", false, vec![slit, slot(3.0), ([21.0, -1.0, 9.0], [22.0, 2.0, 22.0])], [42.0, 22.0, 15.0], 1320.0 - 8.0 - 38.0),
        // the side is cut away above the slit, and what is left of the corner there belongs to none
        ("no side above", false, vec![slit, ([38.0, -1.0, 11.0], [5.0, 46.0, 20.0])], [42.0, 22.0, 5.0], 44.0 * 9.0 + 40.0 * 2.0),
        ("no side above, no roof", false, vec![slit, ([38.0, -1.0, 10.0], [5.0, 46.0, 21.0])], [42.0, 22.0, 5.0], 44.0 * 9.0 + 40.0),
        // the front stays one face over a neck between two slits, under a slot all along
        (
            "neck",
            false,
            vec![slit, ([-1.0, -1.0, 9.0], [16.0, 5.0, 2.0]), ([-1.0, 3.0, 11.0], [44.0, 1.0, 20.0])],
            [42.0, 22.0, 15.0],
            1320.0 - 8.0 - 19.0,
        ),
        // above the slit only a tab 16 wide is left, whose round end runs into both its sides
        ("tab", false, vec![([30.0, -1.0, 9.0], [13.0, 5.0, 2.0]), ([30.0, 3.0, 9.0], [13.0, 1.0, 22.0])], [42.0, 22.0, 15.0], 1320.0 - 8.0 - 19.0),
        // the side stops at a groove, and is set back by 1 behind it
        (
            "groove",
            true,
            vec![([36.0, 20.0, -1.0], [7.0, 2.0, 32.0]), ([41.0, 22.0, -1.0], [2.0, 23.0, 32.0])],
            [42.0, 14.0, 15.0],
            600.0 - rims / 2.0,
        ),
    ];
    let mut wrong = Vec::new();
    for (name, rim, cuts, at, section) in parts {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 42, "width": 44, "height": 30, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8, "edges": [[42, 0, 15], [42, 44, 15], [0, 0, 15], [0, 44, 15]]}));
        if rim {
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": if name == "patch of 2" { 2 } else { 4 }, "edges": [[21, 0, 30]]}));
        }
        if name == "tab" {
            for (corner, length, width) in [([-1.0, -1.0, 11.0], 27.0, 46.0), ([25.0, -1.0, 11.0], 18.0, 9.0)] {
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": corner, "length": length, "width": width, "height": 20, "operation": "cut", "targets": ["P"]}),
                );
            }
            let end = json!({"radius": 8, "height": 19, "base": [34, 8, 11], "axis": [0, 0, 1], "operation": "join", "targets": ["P"]});
            run(&mut s, "solid.cylinder", end);
        }
        if let Some((inner, outer)) = [("pin of 1", (1.0, 2.0)), ("pin of 2.5", (2.5, 3.0))].into_iter().find_map(|(n, r)| (n == name).then_some(r)) {
            run(&mut s, "solid.cylinder", json!({"radius": outer, "height": 7, "base": [36, 4, 15], "axis": [1, 0, 0], "body_name": "T"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": inner, "height": 9, "base": [35, 4, 15], "axis": [1, 0, 0], "operation": "cut", "targets": ["T"]}),
            );
            run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "cut"}));
        }
        for (corner, [length, width, height]) in cuts {
            run(
                &mut s,
                "solid.box",
                json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "cut", "targets": ["P"]}),
            );
        }
        let before = volume(&mut s);
        for d in [2.0, 0.322, -0.4] {
            let offset = ("solid.offset_face", json!({"body": "P", "faces": [at], "distance": d}));
            let transform = ("solid.transform_face", json!({"body": "P", "face": at, "translate": [d, 0, 0]}));
            for (command, params) in [offset, transform].into_iter().take(if rim { 2 } else { 1 }) {
                let label = format!("{name}: {command} by {d}");
                // (the tab moved in is built on main, by the edit that moves the side without its round)
                if name == "tab" && d < 0.0 {
                    continue;
                }
                let done = s.execute(command, &params);
                if done.is_ok() {
                    let (got, want) = (volume(&mut s), before + d * section);
                    if rel(got, want) >= 1e-9 {
                        wrong.push(format!("{label}: {got}, want {want}"));
                    }
                    run(&mut s, "edit.undo", json!({}));
                } else if name == "groove" {
                    wrong.push(format!("{label}: {done:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same slit, where what it cuts off does not touch the moved side's own round: a corner of two
/// arcs that run into each other (8 beside the side, then 20), under top rounds of 4, and the patch
/// where rounds of 8, 4 and 3 meet, on a surface with no name. Whole, both corners move with the side.
/// The slot may also take the far arc's whole height beside the side's own arc, and the side may
/// move along a front that leans to it. The arcs without the top rounds are left out, as main builds
/// them wrong, cut or not. One half of a boss's top parted by a slot moves with its half of the rim,
/// and the other half stays. The volumes are V = V0 + d A, with A the section of what the moved face ends.
#[test]
fn a_corner_whole_but_for_its_far_end_is_followed_to_there() {
    let g = |t: f64| t / 2.0 * (16.0 - t * t).sqrt() + 8.0 * (t / 4.0).det_asin();
    // the half of a disc of 15 past the chord at `a`
    let past = |a: f64| 225.0 * (PI / 2.0 - (a / 15.0).det_asin()) - a * (225.0 - a * a).sqrt();
    // the front's top round alone: neither corner at the back is rounded
    let front = 1320.0 - (4.0 - PI) * 4.0;
    let arcs_cut = vec![([15.0, -1.0, 9.0], [28.0, 5.0, 2.0]), ([15.0, 3.0, 9.0], [28.0, 1.0, 22.0])];
    let patch_cut = vec![([21.0, -1.0, 26.5], [22.0, 5.0, 0.5]), ([21.0, 3.0, 26.5], [22.0, 1.0, 4.5])];
    let slot = |y: f64, width: f64| vec![([-20.0, y, 22.0], [40.0, width, 10.0])];
    // the front leans by atan(1/2), and what cuts it is turned as far
    let lean = 1.25_f64.sqrt();
    let lean_cut = vec![([17.0, -1.0, 26.5], [33.0, 5.0, 0.5]), ([17.0, 3.0, 26.5], [33.0, 1.0, 4.5])];
    // (the name, whether the moves must build, the cuts, the section)
    let parts = [
        ("arcs", true, vec![], front),
        ("arcs, cut", false, arcs_cut, front - 8.0 - 15.0 - g(1.0)),
        (
            "arcs, cut into the near one",
            false,
            vec![([15.0, -1.0, 9.0], [28.0, 7.0, 2.0]), ([15.0, 3.0, 9.0], [28.0, 3.0, 22.0])],
            front - 12.0 - 45.0 - g(1.0) - 8.0,
        ),
        // the side ends above z = 15, and the far arc goes on below it past the slot
        (
            "arcs, side cut below",
            false,
            vec![([30.0, 10.5, -1.0], [13.0, 34.5, 16.0]), ([15.0, -1.0, 9.0], [28.0, 7.0, 2.0]), ([15.0, 3.0, -1.0], [28.0, 3.0, 10.0])],
            front - 15.0 * 33.5 - 12.0 - 27.0,
        ),
        ("leaning", true, vec![], 1320.0 - lean * (4.0 - PI) * 4.0),
        ("leaning, cut", false, lean_cut, 1320.0 - lean * ((4.0 - PI) * 4.0 + g(1.0) - g(0.5) + g(1.0) - 1.0)),
        ("sizes", true, vec![], front),
        ("sizes, cut", false, patch_cut, front - (g(1.0) - g(0.5) + g(1.0) - 1.0)),
        ("boss", true, slot(-2.0, 4.0), past(2.0)),
        ("boss, slot off centre", true, slot(-8.0, 4.0), past(-4.0)),
        ("boss, slot near the edge", true, slot(-11.5, 2.5), past(-9.0)),
    ];
    let mut wrong = Vec::new();
    for (name, builds, cuts, section) in parts {
        let mut s = Session::default();
        let boss = name.starts_with("boss");
        if name.starts_with("arcs") {
            let h = 0.5_f64.sqrt();
            let (near, far) = ([34.0, 20.0 - 12.0 * h], [34.0 - 12.0 * h, 20.0]);
            let (start, joint, end) = ([42.0, near[1]], [near[0] + 8.0 * h, near[1] - 8.0 * h], [far[0], 0.0]);
            run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
            run(&mut s, "sketch.line", json!({"points": [end, [0, 0], [0, 44], [42, 44], start]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": near, "start": start, "end": joint, "clockwise": true}));
            run(&mut s, "sketch.arc.center_point", json!({"center": far, "start": joint, "end": end, "clockwise": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "P"}));
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": 4, "edges": [[21, 0, 30]]}));
        } else if name.starts_with("leaning") {
            run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [42, 21], [42, 65], [0, 44], [0, 0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "P"}));
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8, "edges": [[42, 21, 15]]}));
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": 4, "edges": [[20, 10, 30]]}));
        } else if boss {
            run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 30, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "P"}));
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": 3, "edges": [[15, 0, 30]]}));
        } else {
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 42, "width": 44, "height": 30, "body_name": "P"}));
            let edges = json!([[42, 0, 15], [21, 0, 30], [42, 22, 30]]);
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": 4, "edge_radii": [8, 4, 3], "tangent_chain": false}));
        }
        for (corner, [length, width, height]) in cuts {
            run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "body_name": "T"}));
            if name.starts_with("leaning") {
                let angle = format!("{} deg", 0.5_f64.det_atan().to_degrees());
                run(&mut s, "solid.move", json!({"bodies": ["T"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": angle}));
            }
            run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "cut"}));
        }
        let at = if boss { [0.0, 8.0, 30.0] } else { [42.0, 40.0, 20.0] };
        let before = volume(&mut s);
        for d in [2.0, 0.322, -0.4] {
            let offset = ("solid.offset_face", json!({"body": "P", "faces": [at], "distance": d}));
            let transform = |by: [f64; 3]| ("solid.transform_face", json!({"body": "P", "face": at, "translate": by}));
            // along the leaning front, or straight out: the same body, but the front changes, so the
            // second may be refused
            let moves = if boss {
                vec![(builds, offset), (builds, transform([0.0, 0.0, d]))]
            } else if name.starts_with("leaning") {
                vec![(false, offset), (builds, transform([d, d / 2.0, 0.0])), (false, transform([d, 0.0, 0.0]))]
            } else {
                vec![(builds, offset), (builds, transform([d, 0.0, 0.0]))]
            };
            for (builds, (command, params)) in moves {
                let label = format!("{name}: {command} {params}");
                let done = s.execute(command, &params);
                if done.is_ok() {
                    let (got, want) = (volume(&mut s), before + d * section);
                    if rel(got, want) >= 1e-9 {
                        wrong.push(format!("{label}: {got}, want {want}"));
                    }
                    run(&mut s, "edit.undo", json!({}));
                } else if builds {
                    wrong.push(format!("{label}: {done:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #42854: so it does with a Delete Face, a Combine or a Split Body after it that doesn't touch it. Each
/// can bring an older face to a round, so the part as the fillet left it tells that this one was there.
/// A Delete Face that takes the round away, with its rib, leaves the slot's wall free to move.
#[test]
fn a_round_on_a_slot_s_edge_is_refused_after_a_feature_that_could_bring_a_face_to_it() {
    let part = RibBySlot { side: 1.0 };
    let measured = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["P"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let slot = |by: f64| json!({"body": "P", "faces": [[5, -4, 5]], "distance": by});
    for between in ["delete", "combine", "split"] {
        let mut s = part.drawn(0.0, 0.0);
        part.round(&mut s, 0.0);
        match between {
            "delete" => {
                run(&mut s, "solid.fillet", json!({"body": "P", "radius": 2, "edges": [[-40, -20, 12]]}));
                let k = 2.0 - 2.0_f64.sqrt();
                run(&mut s, "face.delete", json!({"faces": [[k - 40.0, k - 20.0, 12.0]]}));
                assert!(rel(measured(&mut s), RibBySlot::volume(0.0, 0.0)) < 1e-9);
            }
            "combine" => {
                run(&mut s, "solid.box", json!({"corner": [20, -1, 15], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "T"}));
                run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "join"}));
                assert!(rel(measured(&mut s), RibBySlot::volume(0.0, 0.0) + 100.0) < 1e-9);
            }
            _ => {
                let plane = json!({"origin": [-20, 0, 0], "normal": [1, 0, 0]});
                run(&mut s, "solid.split_body", json!({"body": "P", "plane": plane, "keep_name_at": [0, -10, 20]}));
                assert!(rel(measured(&mut s), RibBySlot::volume(0.0, 0.0) - 20.0 * 20.0 * 24.0) < 1e-9);
            }
        }
        let before = measured(&mut s);
        for by in [0.5, -0.5] {
            for (command, params) in
                [("solid.offset_face", slot(by)), ("solid.transform_face", json!({"body": "P", "face": [5, -4, 5], "translate": [by, 0, 0]}))]
            {
                let e = s.execute(command, &params).unwrap_err().to_string();
                assert!(e.contains("move the face first, then make the fillet"), "{between}, {command} by {by}: {e}");
                assert!(rel(measured(&mut s), before) < 1e-12, "{between}, {command} by {by}: unchanged");
            }
        }
    }

    // the round is about (6, sqrt(8)), from the rib at 180 degrees to the slot's edge at (5, 0)
    let y = 8.0_f64.sqrt();
    let mid = PI + 0.5 * y.det_atan2(1.0);
    let on_round = [6.0 + FOOT * mid.det_cos(), y + FOOT * mid.det_sin(), 5.0];
    let mut s = part.drawn(0.0, 0.0);
    part.round(&mut s, 0.0);
    run(&mut s, "face.delete", json!({"faces": [on_round, [3, 6, 5], [-3, 4, 5], [0, 8, 5], [0, 4, 10]]}));
    for by in [0.5, -0.5] {
        run(&mut s, "solid.offset_face", slot(by));
        let (got, want) = (volume(&mut s), 80.0 * 20.0 * 24.0 - (8.0 - by) * 5.0 * 12.0);
        assert!(rel(got, want) < 1e-9, "without the round, by {by}: {got}, want {want}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// #42854: the refusal after a Delete Face holds for a design opened from a file, where only the move
/// is worked out, after an earlier feature is edited, and with a second component beside the part.
#[test]
fn a_round_on_a_slot_s_edge_is_refused_after_a_delete_face_in_an_opened_design_too() {
    let dir = std::env::temp_dir().join(format!("solidcraft-round-on-edge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rib.sc");
    let part = RibBySlot { side: 1.0 };
    let mut s = part.drawn(0.0, 0.0);
    part.round(&mut s, 0.0);
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 2, "edges": [[-40, -20, 12]]}));
    let k = 2.0 - 2.0_f64.sqrt();
    run(&mut s, "face.delete", json!({"faces": [[k - 40.0, k - 20.0, 12.0]]}));
    run(&mut s, "file.save", json!({"path": path}));
    let slot = json!({"body": "P", "faces": [[5, -4, 5]], "distance": 0.5});
    let refused = |s: &mut Session, what: &str| {
        let e = s.execute("solid.offset_face", &slot).unwrap_err().to_string();
        assert!(e.contains("move the face first, then make the fillet"), "{what}: {e}");
    };
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    refused(&mut opened, "opened");
    run(&mut opened, "timeline.edit", json!({"feature": "Box1", "set": {"height": 26}}));
    let taller = RibBySlot::volume(0.0, 0.0) + 80.0 * 20.0 * 2.0;
    assert!(rel(volume(&mut opened), taller) < 1e-9, "{}, want {taller}", volume(&mut opened));
    refused(&mut opened, "an earlier feature edited");
    run(&mut opened, "component.create", json!({"name": "Beside"}));
    run(&mut opened, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "B"}));
    refused(&mut opened, "a second component");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #42854: a Delete Face that brings an older wall up to a fillet, which ends there then: the wall
/// still moves. [`CutFoot`]'s block with a lip 2 thick on a base that ends at x 2; the lip's end, its
/// underside and the floor are deleted, and the base's wall goes up to the round, as the cut's does.
#[test]
fn a_wall_that_a_delete_face_brought_to_a_fillet_still_moves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-8, 0, -10], "length": 10, "width": 20, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [-8, 0, -2], "length": 30, "width": 20, "height": 2, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.box", serde_json::from_str(CutFoot::BLOCK[1]).unwrap());
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 10, 0]], "radius": 4}));
    run(&mut s, "face.delete", json!({"faces": [[22, 10, -1], [12, 10, -2], [15, 10, 0]]}));
    let before = volume(&mut s);
    assert!(rel(before, CutFoot::volume(2.0)) < 1e-9, "{before}, want {}", CutFoot::volume(2.0));
    for d in [0.5, -0.5] {
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[2, 10, -5]], "distance": d}));
        let got = volume(&mut s);
        assert!(rel(got, CutFoot::volume(2.0 + d)) < 1e-9, "by {d}: {got}, want {}", CutFoot::volume(2.0 + d));
        run(&mut s, "edit.undo", json!({}));
    }
}
