//! Which weld type a click means ([`weld_type_for`]): one table of joints and clicks, so that a
//! change of what a click proposes shows in one place.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp};

use crate::weld_build::weld_type_for;
use crate::weld_motion_tests::{UP, block};

/// A click on part `.0`: on its face there, or on its edge there with `true`.
type Click = (&'static str, [f64; 3], bool);

/// The solid the closed outline `corners` (radius, height) turned about z makes.
fn turned(corners: &[(f64, f64)]) -> Body {
    use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
    let xz = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let points: Vec<Vec2> = corners.iter().map(|&(r, z)| Vec2::new(r, z)).collect();
    let region = Region2 { outer: Loop2::polygon(&points), holes: Vec::new() };
    solidcraft_kernel::revolve(&xz, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), TAU).unwrap().remove(0)
}

/// The flat bar of outline `ring`, `t` thick on z 0.
fn plate(ring: &[[f64; 2]], t: f64) -> Body {
    let n = ring.len();
    let side = |k: usize| Curve::Line { start: [ring[k][0], ring[k][1], 0.0], end: [ring[(k + 1) % n][0], ring[(k + 1) % n][1], 0.0] };
    profiles::extrude_curves(&(0..n).map(side).collect::<Vec<_>>(), UP, t, true).unwrap()
}

fn cut(body: &Body, tool: &Body) -> Body {
    solidcraft_kernel::boolean(body, tool, BoolOp::Cut).unwrap().unwrap()
}

fn round(from: [f64; 3], along: [f64; 3], r: f64, long: f64) -> Body {
    solidcraft_kernel::cylinder(from.into(), along.into(), r, long).unwrap()
}

/// A box section along x, 100 by 100 under z 0, its long edges rounded 10.
fn rounded_run() -> Body {
    use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    let across = Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let (r, centres) = (10.0, [[40.0, -10.0], [-40.0, -10.0], [-40.0, -90.0], [40.0, -90.0]]);
    let mut segs = Vec::new();
    for (k, c) in centres.iter().enumerate() {
        let (start, next) = (k as f64 * FRAC_PI_2, centres[(k + 1) % 4]);
        let (x, y) = (r * (start + FRAC_PI_2).det_cos(), r * (start + FRAC_PI_2).det_sin());
        segs.push(Seg2::Arc { center: Vec2::new(c[0], c[1]), radius: r, start, sweep: FRAC_PI_2 });
        segs.push(Seg2::Line { a: Vec2::new(c[0] + x, c[1] + y), b: Vec2::new(next[0] + x, next[1] + y) });
    }
    solidcraft_kernel::extrude_planar_regions(&across, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], -100.0, 100.0).unwrap()
}

/// Two plates 8 thick side by side, `gap` apart, their upper edges bevelled 45 degrees down to `root`.
fn vee(gap: f64, root: f64) -> [Body; 2] {
    [(-60.0, 0.0, 0.0), (gap, 60.0 + gap, gap)].map(|(from, to, edge)| {
        let plate = block([from, 0.0, 0.0], [to, 80.0, 8.0]);
        solidcraft_kernel::chamfer(&plate, &[[edge, 40.0, 8.0].into()], 8.0 - root).unwrap()
    })
}

/// Each joint by hand: the weld that fits it is the one a click on it proposes. Every difference is
/// told, not the first alone.
#[test]
fn each_joint_and_click_means_its_weld_type() {
    let mut wrong = Vec::new();
    let mut told = |what: &str, parts: &[(&str, &Body)], clicks: &[Click], want: Option<&str>| {
        let picks: Vec<_> = clicks
            .iter()
            .map(|&(name, p, edge)| {
                let body = parts.iter().find(|(n, _)| *n == name).unwrap().1;
                let index = if edge { body.nearest_edge(p.into(), 1e-3).unwrap().unwrap().0 } else { body.nearest_face(p.into()).unwrap().1 };
                (name, index, edge, p)
            })
            .collect();
        let got = weld_type_for(parts, &picks);
        if got != want {
            wrong.push(format!("{what}: {got:?}, not {want:?}"));
        }
    };

    // joints as clear as they come: these stay as they are
    let (base, web) = (block([-50.0, -50.0, 0.0], [50.0, 50.0, 10.0]), block([-40.0, -4.0, 10.0], [40.0, 4.0, 60.0]));
    let tee = [("base", &base), ("web", &web)];
    told("T joint, both faces", &tee, &[("base", [0.0, 30.0, 10.0], false), ("web", [0.0, 4.0, 40.0], false)], Some("fillet"));
    told("T joint, the web's foot edge", &tee, &[("web", [0.0, 4.0, 10.0], true)], Some("fillet"));
    let [left, right] = vee(2.0, 2.0);
    told("V with a gap, the root face", &[("left", &left), ("right", &right)], &[("left", [0.0, 40.0, 1.0], false)], Some("butt"));

    // a 90 degree V, one bevel clicked high and low, open and shut at its root
    let open = [("left", &left), ("right", &right)];
    told("open V, one bevel, high", &open, &[("left", [-5.4, 40.0, 7.4], false)], Some("butt"));
    told("open V, one bevel, low", &open, &[("left", [-0.6, 40.0, 2.6], false)], Some("butt"));
    let [l, r] = vee(0.0, 2.0);
    let shut = [("left", &l), ("right", &r)];
    told("shut V, one bevel", &shut, &[("left", [-3.0, 40.0, 5.0], false)], Some("butt"));
    told("shut V, both bevels", &shut, &[("left", [-3.0, 40.0, 5.0], false), ("right", [3.0, 40.0, 5.0], false)], Some("butt"));
    told("shut V, the root edge", &shut, &[("left", [0.0, 40.0, 2.0], true)], Some("butt"));

    // a disc in a hole, both chamfered: a round V
    for gap in [2.0, 0.0] {
        let hole = turned(&[(0.0, -1.0), (40.0 + gap, -1.0), (40.0 + gap, 2.0), (47.0 + gap, 9.0), (0.0, 9.0)]);
        let ring = cut(&block([-80.0, -80.0, 0.0], [80.0, 80.0, 8.0]), &hole);
        let disc = turned(&[(0.0, 0.0), (40.0, 0.0), (40.0, 2.0), (34.0, 8.0), (0.0, 8.0)]);
        let parts = [("plate", &ring), ("disc", &disc)];
        let (outer, inner) = ([0.0, 44.0 + gap, 6.0], [0.0, 36.0, 6.0]);
        told(&format!("round V, gap {gap}, the hole's bevel"), &parts, &[("plate", outer, false)], Some("butt"));
        told(&format!("round V, gap {gap}, the disc's bevel"), &parts, &[("disc", inner, false)], Some("butt"));
        told(&format!("round V, gap {gap}, both bevels"), &parts, &[("plate", outer, false), ("disc", inner, false)], Some("butt"));
    }

    // a tab standing in a slot, 2 below the plate's top, and one level with it
    for (top, level) in [(38.0, false), (40.0, true)] {
        let slotted = cut(&block([-50.0, -45.0, 34.0], [50.0, 45.0, 40.0]), &block([-20.3, -3.3, 33.0], [20.3, 3.3, 41.0]));
        let tab = block([-20.0, -3.0, 0.0], [20.0, 3.0, top]);
        let parts = [("plate", &slotted), ("tab", &tab)];
        let (p, q) = (("plate", [-35.0, 20.0, 40.0], false), ("tab", [5.0, 0.0, top], false));
        let what = if level { "level tab" } else { "sunk tab" };
        told(&format!("{what}, the slot's wall"), &parts, &[("plate", [5.0, 3.3, 39.0], false)], Some(if level { "butt" } else { "plug" }));
        if !level {
            told(&format!("{what}, the plate's top and the tab's"), &parts, &[p, q], Some("plug"));
            told(&format!("{what}, the tab's top and the plate's"), &parts, &[q, p], Some("plug"));
        }
    }

    // a plate with two slots, a tab in each, all three clicked, the tabs first
    let slots = [-20.0, 20.0].map(|y| block([-20.3, y - 3.3, 33.0], [20.3, y + 3.3, 41.0]));
    let slotted = slots.iter().fold(block([-50.0, -45.0, 34.0], [50.0, 45.0, 40.0]), |plate, slot| cut(&plate, slot));
    let [one, two] = [-20.0, 20.0].map(|y| block([-20.0, y - 3.0, 0.0], [20.0, y + 3.0, 38.0]));
    let parts = [("plate", &slotted), ("one", &one), ("two", &two)];
    let (p, q, r) = (("one", [5.0, -20.0, 38.0], false), ("two", [5.0, 20.0, 38.0], false), ("plate", [-35.0, 0.0, 40.0], false));
    told("two sunk tabs and their plate, the tabs first", &parts, &[p, q, r], Some("plug"));
    told("two sunk tabs and their plate, the plate first", &parts, &[r, p, q], Some("plug"));

    // an open ring of one part, its two ends facing across a slit: parallel, and 4 degrees apart
    for (inner, outer, what) in [(1.0, 1.0, "parallel"), (0.8, 1.5, "4 degrees apart")] {
        let ring = [
            [20.0, inner],
            [30.0, outer],
            [30.0, 30.0],
            [-30.0, 30.0],
            [-30.0, -30.0],
            [30.0, -30.0],
            [30.0, -outer],
            [20.0, -inner],
            [20.0, -20.0],
            [-20.0, -20.0],
            [-20.0, 20.0],
            [20.0, 20.0],
        ];
        let split = plate(&ring, 3.0);
        told(&format!("a ring's slit, its ends {what}"), &[("ring", &split)], &[("ring", [25.0, (inner + outer) / 2.0, 1.5], false)], Some("butt"));
    }

    // two flat bars mitred: a frame's corner
    let a = plate(&[[-20.0, -20.0], [60.0, -20.0], [60.0, 20.0], [20.0, 20.0]], 5.0);
    let b = plate(&[[-20.0, -20.0], [20.0, 20.0], [20.0, 60.0], [-20.0, 60.0]], 5.0);
    let frame = [("a", &a), ("b", &b)];
    // (level plates that meet end to end: the butt weld it is with the bars cut square, B4-U3)
    told("mitred bars, the top seam", &frame, &[("a", [0.0, 0.0, 5.0], true)], Some("butt"));
    told("mitred bars, the outside corner", &frame, &[("a", [-20.0, -20.0, 2.5], true)], Some("edge"));
    told("mitred bars, the inside corner", &frame, &[("a", [20.0, 20.0, 2.5], true)], Some("fillet"));

    // a round tube on a base, a gusset cut round it beside it
    let base = block([-60.0, -60.0, 0.0], [60.0, 60.0, 20.0]);
    let tube = cut(&round([0.0, 0.0, 20.0], UP, 19.0, 100.0), &round([0.0, 0.0, 19.0], UP, 18.0, 102.0));
    let gusset = cut(&block([-3.0, -50.0, 20.0], [3.0, 0.0, 80.0]), &round([0.0, 0.0, 19.0], UP, 19.0, 102.0));
    let parts = [("base", &base), ("gusset", &gusset), ("tube", &tube)];
    told("tube beside a gusset, its foot edge", &parts, &[("tube", [19.0, 0.0, 20.0], true)], Some("fillet"));
    told("tube beside a gusset, its side", &parts, &[("tube", [19.0, 0.0, 30.0], false)], Some("fillet"));
    // (the gusset the first part the design lists: its round edge lies along the foot)
    let first = [("gusset", &gusset), ("base", &base), ("tube", &tube)];
    told("tube beside a gusset listed first, its foot edge", &first, &[("tube", [19.0, 0.0, 20.0], true)], Some("fillet"));
    told("tube alone on a base, its side", &[("base", &base), ("tube", &tube)], &[("tube", [19.0, 0.0, 30.0], false)], Some("fillet"));

    // a branch a little narrower than the rounded box section it stands on
    let (run, branch) = (rounded_run(), block([-45.0, -45.0, 0.0], [45.0, 45.0, 80.0]));
    let on_round = [0.0, 40.0 + 10.0 * FRAC_1_SQRT_2, 10.0 * FRAC_1_SQRT_2 - 10.0];
    let clicks = [("branch", [0.0, 45.0, 40.0], false), ("run", on_round, false)];
    told("branch on a rounded edge, its wall and the round", &[("run", &run), ("branch", &branch)], &clicks, Some("fillet"));

    // two round bars that cross, touching and 1 apart
    for gap in [0.0, 1.0] {
        let low = round([-60.0, 0.0, -10.0], [1.0, 0.0, 0.0], 10.0, 120.0);
        let high = round([0.0, -60.0, 10.0 + gap], [0.0, 1.0, 0.0], 10.0, 120.0);
        let parts = [("low", &low), ("high", &high)];
        let (p, q) = (("low", [5.0, 0.0, 0.0], false), ("high", [0.0, -40.0, 20.0 + gap], false));
        told(&format!("crossing bars, gap {gap}, both sides"), &parts, &[p, q], Some("fillet"));
        told(&format!("crossing bars, gap {gap}, one side"), &parts, &[p], Some("fillet"));
    }

    assert!(wrong.is_empty(), "{} of the clicks mean another type:\n{}", wrong.len(), wrong.join("\n"));
}
