//! Offset Face on a plate's side where a boss's foot round runs over the plate's rounded corner
//! beside that side (#39443).

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// A boss of radius `b` and height `h` at (`x`, `y`) with a foot round of radius `f`.
#[derive(Clone, Copy)]
struct Boss {
    b: f64,
    h: f64,
    f: f64,
    x: f64,
    y: f64,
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
            let boss = json!({"base": [o.x, o.y, self.t - 1.0], "radius": o.b, "height": o.h + 1.0, "operation": "join", "targets": ["P"]});
            run(&mut s, "solid.cylinder", boss);
            run(&mut s, "solid.fillet", json!({"body": "P", "radius": o.f, "edges": [[o.x - o.b, o.y, self.t]]}));
        }
        s
    }

    /// The volume with the +x side moved out by `d`: the plate, the bosses and their foot rounds.
    /// A foot round is `f (1 - cos a)` high at `b + f (1 - sin a)` from the boss's axis, over the
    /// part of the circle there that lies on the plate. The circle of radius `r` about the axis,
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
                let r = o.b + o.f * (1.0 - a.det_sin());
                let cos = (self.c * self.c - s * s - r * r) / (2.0 * s * r);
                let off = if cos < 1.0 { cos.max(-1.0).det_acos() } else { 0.0 };
                v += o.f * (1.0 - a.det_cos()) * r * 2.0 * (PI - off) * o.f * a.det_cos() * step;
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
    let boss = Boss { b: 5.77, h: 11.63, f: 1.208, x: 20.453, y: 19.777 };
    let plate = Plate { l: 55.4, w: 53.7, t: 6.74, c: 8.01, bosses: &[boss] };
    plate.moves(0.263);
    plate.moves(1.5);
    let boss = Boss { b: 4.53, h: 8.0, f: 0.508, x: 9.099, y: 12.545 };
    let plate = Plate { l: 35.0, w: 36.44, t: 4.54, c: 11.28, bosses: &[boss] };
    plate.moves(-0.578);
    plate.moves(0.4);
}

/// A boss at each end of the side: the two corners come off one after the other.
#[test]
fn a_side_moves_between_two_foot_rounds_that_run_over_its_corners() {
    let boss = Boss { b: 3.443, h: 8.0, f: 1.374, x: 19.862, y: 18.193 };
    let bosses = [boss, Boss { y: -18.193, ..boss }];
    let plate = Plate { l: 52.47, w: 48.49, t: 7.67, c: 9.92, bosses: &bosses };
    plate.moves(-1.248);
    plate.moves(0.8);
}

/// A side moved in under the foot chamfers of a boss at each end. They were left whole and hung over
/// it: 26005.034 for 26002.493. Refused as in 0.73.0, the part as it was.
#[test]
fn a_side_is_not_moved_in_under_a_foot_chamfer_left_whole() {
    let (l, w, t) = (60.135, 41.9822, 10.0465);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8.2865, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    for y in [34.1381, 7.8441] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [55.2472, y, t - 1.0], "radius": 3.6165, "height": 15.9742, "operation": "join", "targets": ["P"]}),
        );
        run(&mut s, "solid.chamfer", json!({"body": "P", "distance": 1.2692, "edges": [[51.6307, y, t]]}));
    }
    let before = volume(&mut s);
    let moved = s.execute("solid.offset_face", &json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": -0.7912}));
    assert!(moved.is_err(), "{moved:?}: {}", volume(&mut s));
    assert!(rel(volume(&mut s), before) < 1e-9);
}

/// The issue's first plate made at its moved size: the foot round runs over the corner by 0.09 and
/// by 0.02 mm, where its line on the corner's wall rises 0.003 and 0.0002 mm over the plate's top.
/// 0.72.0 refused both as larger than the faces allow.
#[test]
fn a_foot_round_builds_that_only_just_runs_over_a_corner() {
    for d in [0.15, 0.28] {
        let boss = Boss { b: 5.77, h: 11.63, f: 1.208, x: 20.453 - d / 2.0, y: 19.777 };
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
    let boss = Boss { b: 5.409, h: 7.7191, f: 1.5729, x: 34.0127 - l / 2.0, y: 32.5423 - w / 2.0 };
    let bosses = [boss, Boss { y: -boss.y, ..boss }];
    // Only the corners on the moved side are rounded, and a hole goes through.
    let want = Plate { l, w, t, c, bosses: &bosses }.volume(-0.3353) + (2.0 - PI / 2.0) * c * c * t - PI * 2.9718 * 2.9718 * t;
    let (rebuilt, same, there) = measured(&mut s);
    assert!(rel(rebuilt, want) < 1e-7, "{rebuilt}, want {want}");
    assert!((same - peg).abs() < 1e-9, "{same}");
    assert!(at.iter().flatten().zip(there.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{there:?}, saved {at:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
