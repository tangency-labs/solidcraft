//! Tangent rollover: a concave round whose contact line reaches a smooth edge of the face it
//! rolls on, and rolls on across it onto the face beyond.
//!
//! Also a convex round that, past a radius, rolls on its edge's faces only past an end of the
//! edge (SolidCraft's fuzz `atomic_commands` seed 2, body `b27`): refused, naming the radius at
//! which it first has a section between the edge's ends, and that radius builds.
//!
//! The body is an L step swept 10 along z, its section in the xy plane: a wall x = 0 standing on
//! a strip y = 0 that is `w` wide, then a cliff x = w down to y = -5. The cliff's rim (w, 0) is
//! rounded `r1` first, which leaves the strip flat for `a = w - r1` and runs it on tangentially
//! into the rim's round. The wall's foot (0, 0) is then rounded `r`: past `a`, the ball rolls off
//! the flat onto the rim's round, the whole length of the edge, and the strip is consumed.

#![allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use std::f64::consts::PI;

use cad_geom::Aabb3;
use common::edge_at;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::split::{split_faces, Tool};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{
    blend_with, carried_faces, carry_on, edge_rides_left, lost_beside, make_box, make_cylinder,
    make_sphere, session, with_bores_unread, BlendOptions, Body, BooleanOp, CarriedFace,
    CarryOnBool, CarryOnOps, CheckLevel, Contract, EdgeOverflow, Error, FitKind, Lids, PastTurn,
    Raised, RoomReason,
};
use solidcore_ops::{make_cone, make_wedge};
use solidcore_record::brep::Surface as RecordSurface;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

const LENGTH: f64 = 10.0;

/// SolidCraft's fix set (`solidcraft_fixes.rs`, the set SolidCraft runs).
fn fixes() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
}

/// The L step with a strip `w` wide.
fn step(w: f64) -> Body {
    let base = make_box([-10.0, -5.0, 0.0], [10.0 + w, 5.0, LENGTH]).unwrap();
    let wall = make_box([-10.0, 0.0, 0.0], [10.0, 10.0, LENGTH]).unwrap();
    boolean(base, wall, BooleanOp::Union).unwrap().unwrap()
}

/// The section area a concave round `r` at the wall's foot adds, the strip flat for `a` and then
/// a convex round of radius `r1` (centre (a, -r1)): the ball's quarter-square spandrel while it
/// stays on the flat; past it, the region bounded by the wall, the flat, the rim's round up to the
/// ball's contact and the ball (its centre (r, c), (r - a)^2 + (c + r1)^2 = (r + r1)^2), by
/// Green's theorem over its arcs.
fn added_area(a: f64, r1: f64, r: f64) -> f64 {
    if r <= a {
        return r * r * (1.0 - PI / 4.0);
    }
    let c = (det::powi(r + r1, 2) - det::powi(r - a, 2)).sqrt() - r1;
    // the contact on the rim's round, at angle t1 about its centre
    let t1 = det::atan2(c + r1, r - a);
    // the ball's contact with the round, at angle s0 about the ball's centre
    let s0 = t1 - PI;
    // ∮ (x dy - y dx) / 2: segments wall (0,c)->(0,0) and flat (0,0)->(a,0) give nothing (x = 0,
    // y = 0); the arcs give r^2 dt/2 + (centre x sin-ish terms)
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        // ∫ (x y' - y x') / 2 dt for x = cx + rad cos t, y = cy + rad sin t
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    // the boundary runs clockwise: wall down, flat out, round from pi/2 down to t1, ball from s0 to -pi
    let total = arc(a, -r1, r1, PI / 2.0, t1) + arc(r, c, r, s0, -PI);
    total.abs()
}

/// The volume after rounding the rim `r1` and the foot `r` of the step `w` wide, checked.
fn rounded(w: f64, r1: f64, r: f64) -> f64 {
    let b = step(w);
    if r1 > 0.0 {
        let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
    }
    let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "w {w} r1 {r1} r {r}: {report}");
    b.volume(1e-9).unwrap()
}

fn expected(w: f64, r1: f64, r: f64) -> f64 {
    let step = (10.0 + w) * 5.0 * LENGTH + 10.0 * 10.0 * LENGTH;
    step - LENGTH * r1 * r1 * (1.0 - PI / 4.0) + LENGTH * added_area(w - r1, r1, r)
}

#[test]
fn the_area_oracle_agrees_with_a_polygon() {
    // the closed form against a fine polygon of the same boundary
    for &(a, r1, r) in &[
        (1.0_f64, 2.0_f64, 1.5_f64),
        (1.0, 2.0, 2.0),
        (1.0, 2.0, 3.0),
        (0.5, 1.0, 2.0),
    ] {
        let c = (det::powi(r + r1, 2) - det::powi(r - a, 2)).sqrt() - r1;
        let t1 = det::atan2(c + r1, r - a);
        let mut pts = vec![(0.0, c), (0.0, 0.0), (a, 0.0)];
        let n = 20000;
        for i in 1..=n {
            let t = PI / 2.0 + (t1 - PI / 2.0) * f64::from(i) / f64::from(n);
            pts.push((a + r1 * det::cos(t), -r1 + r1 * det::sin(t)));
        }
        for i in 1..=n {
            let t = (t1 - PI) + (-PI - (t1 - PI)) * f64::from(i) / f64::from(n);
            pts.push((r + r * det::cos(t), c + r * det::sin(t)));
        }
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        let polygon = twice.abs() / 2.0;
        let closed = added_area(a, r1, r);
        assert!(
            (polygon - closed).abs() < 1e-6,
            "{a} {r1} {r}: {polygon} vs {closed}"
        );
    }
}

/// Controls: the round within the flat, and the round with no rim round, build exactly today.
#[test]
fn controls_build_exactly() {
    fixes();
    for &(w, r1, r) in &[(3.0, 2.0, 1.0), (3.0, 2.0, 0.5), (3.0, 0.0, 2.0)] {
        let v = rounded(w, r1, r);
        let e = expected(w, r1, r);
        assert!(
            (v - e).abs() < 1e-6,
            "w {w} r1 {r1} r {r}: {v}, expected {e}"
        );
    }
}

/// The rollover cases: strip width, rim radius, foot radius (flat left `w - r1` below `r`).
const ROLLOVERS: &[(f64, f64, f64)] = &[
    (3.0, 2.0, 1.1),
    (3.0, 2.0, 1.5),
    (3.0, 2.0, 2.0),
    (3.0, 2.0, 3.0),
    (2.0, 1.0, 2.0),
];

/// The ball rolls off the flat onto the rim's round along the whole edge: built, its volume the
/// closed form, across the threshold r = a and past the strip's whole width.
#[test]
fn full_length_rollover_builds() {
    fixes();
    for &(w, r1, r) in ROLLOVERS {
        let v = rounded(w, r1, r);
        let e = expected(w, r1, r);
        assert!(
            (v - e).abs() < 1e-6,
            "w {w} r1 {r1} r {r}: {v}, expected {e}"
        );
    }
}

/// SolidCraft #39429: sizes at which the round that rolled over was not found from its end
/// section's old guess, and the floor carried on past the rim's round instead, so the foot ended
/// in a ledge: 6709.5868 for the first (as SolidCraft builds it), where the ball leaves 6697.1370.
#[test]
fn full_length_rollover_builds_at_every_size() {
    fixes();
    for &(w, r1, r) in &[
        (6.0, 4.0, 4.0),
        (6.0, 3.0, 5.0),
        (6.54, 5.66, 2.92),
        (5.89, 4.56, 2.8),
        (5.86, 5.5, 4.2),
        (8.53, 7.21, 5.24),
        (7.55, 2.74, 7.27),
        (6.46, 2.51, 6.4),
        (7.34, 4.14, 5.83),
        (6.56, 3.61, 4.21),
    ] {
        // the rim's round is taller than `step`'s cliff at some of these
        let base = make_box([-10.0, -8.0, 0.0], [10.0 + w, 8.0, LENGTH]).unwrap();
        let wall = make_box([-10.0, 0.0, 0.0], [10.0, 14.0, LENGTH]).unwrap();
        let b = boolean(base, wall, BooleanOp::Union).unwrap().unwrap();
        for (x, radius) in [(w, r1), (0.0, r)] {
            let e = edge_at(&b, [x, 0.0, LENGTH / 2.0]);
            blend(&b, Blend::Round, &[e], &[radius], &[], Corners::Filled).unwrap();
        }
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "w {w} r1 {r1} r {r}: {report}");
        let v = b.volume(1e-9).unwrap();
        let sharp = (10.0 + w) * 8.0 + 10.0 * 14.0;
        let e = LENGTH * (sharp - r1 * r1 * (1.0 - PI / 4.0) + added_area(w - r1, r1, r));
        assert!(
            (v - e).abs() < 1e-6,
            "w {w} r1 {r1} r {r}: {v}, expected {e}"
        );
    }
}

/// The plate from `x0` to `x1` and from `y0` to `y1` whose two ends lean: they lie at
/// `z = lean[0] x` and `z = LENGTH + lean[1] x`.
fn leaning_plate([x0, x1]: [f64; 2], [y0, y1]: [f64; 2], lean: [f64; 2]) -> Body {
    let q = [
        [x0, y0, lean[0] * x0],
        [x0, y0, LENGTH + lean[1] * x0],
        [x1, y0, LENGTH + lean[1] * x1],
        [x1, y0, lean[0] * x1],
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: q[i],
            end: q[(i + 1) % 4],
        })
        .collect();
    let up = [0.0, 1.0, 0.0];
    extrude(&sides, up, y1 - y0, 0.0, DraftCorner::default(), true).unwrap()
}

/// The volume a round `r` on the convex edge (0, 0) of a plate `length(x)` long removes. The
/// top is flat for `a` and runs on into a round of radius `r1`, up from the flat where `hollow`
/// (centre (a, r1)) and down where not (centre (a, -r1)). The ball touches the side x = 0 and
/// that round, so its centre (r, c) lies `r1 + r` from the hollow round's axis and `r1 - r` from
/// the other's, and it touches on the line between the two centres. The volume is the integral
/// over x, from 0 to that contact, of the depth from the top to the ball times the plate's length
/// there. Simpson's rule over the angle of the ball, `x = r (1 - cos u)`: it is smooth in `u`.
fn removed_between_leaning_ends(
    (a, r1, r): (f64, f64, f64),
    hollow: bool,
    length: impl Fn(f64) -> f64,
) -> f64 {
    let side = if hollow { 1.0 } else { -1.0 };
    let apart = r1 + side * r;
    let c = side * (r1 - (det::powi(apart, 2) - det::powi(r - a, 2)).sqrt());
    let contact = a + (r - a) * r1 / apart;
    let depth = |x: f64| {
        let along = (x - a).max(0.0);
        let top = side * (r1 - (r1 * r1 - along * along).sqrt());
        top - c - (r * r - (x - r) * (x - r)).max(0.0).sqrt()
    };
    let steps = 2000_u32;
    // two stretches, as the top changes from the flat to the round at x = a
    let stretch = |from: f64, to: f64| {
        let [from, to] = [from, to].map(|x| det::acos(1.0 - x / r));
        let h = (to - from) / f64::from(steps);
        let sum: f64 = (0..=steps)
            .map(|i| {
                let weight = match i {
                    0 => 1.0,
                    i if i == steps => 1.0,
                    i if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                let u = from + h * f64::from(i);
                let x = r * (1.0 - det::cos(u));
                weight * depth(x) * length(x) * r * det::sin(u)
            })
            .sum();
        sum * h / 3.0
    };
    stretch(0.0, a) + stretch(a, contact)
}

/// How the two ends lean: square, parallel at 0.6, 5.7, 30 and 45 degrees, and not parallel.
const LEANS: &[[f64; 2]] = &[
    [0.0, 0.0],
    [0.01, 0.01],
    [0.1, 0.1],
    [0.577, 0.577],
    [1.0, 1.0],
    [-1.0, -1.0],
    [0.3, 0.0],
    [0.5, -0.5],
    [-0.2, 0.7],
];

/// A convex round that rolls over the flat beside it where the plate's ends lean, so that the
/// flat's far edge starts and ends beside the rounded edge's ends and not opposite them. Before,
/// the round was built as if the flat went on, and cut into the hollow round behind it with no
/// word; before a round that falls away it was refused. It takes the ball's volume now.
#[test]
fn a_convex_rollover_between_leaning_ends_takes_the_ball_s_volume() {
    fixes();
    let hollow = [(0.2, 3.0, 0.8), (0.5, 2.0, 1.0), (1.0, 3.0, 2.5)].map(|c| (true, c));
    let falling = CONVEX_ROLLOVERS
        .iter()
        .map(|&(w, r1, r)| (false, (w - r1, r1, r)));
    for (hollow, (a, r1, r)) in hollow.into_iter().chain(falling) {
        for &lean in LEANS {
            let case = format!("hollow {hollow} a {a} r1 {r1} r {r}, lean {lean:?}");
            let x = a + r1;
            let b = if hollow {
                let plate = leaning_plate([0.0, 7.0], [-10.0, 0.0], lean);
                let wall = leaning_plate([x, 7.0], [0.0, 10.0], lean);
                boolean(plate, wall, BooleanOp::Union).unwrap().unwrap()
            } else {
                leaning_plate([0.0, x], [-10.0, 0.0], lean)
            };
            let e = edge_at(&b, [x, 0.0, LENGTH / 2.0 + x * (lean[0] + lean[1]) / 2.0]);
            blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
            let before = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{case}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let got = before - b.volume(1e-9).unwrap();
            let length = |x: f64| LENGTH + (lean[1] - lean[0]) * x;
            let want = removed_between_leaning_ends((a, r1, r), hollow, length);
            assert!(
                (got - want).abs() < 1e-6,
                "{case}: took {got}, by hand {want}"
            );
        }
    }
}

/// The hollow round's own end cut back more steeply than the flat's: at the end the ball's
/// contact lies past where the round stops. What was cut off there is not removed again, so the
/// volume is that of the plate as long as it is after the cut.
#[test]
fn a_convex_rollover_onto_a_round_cut_back_at_its_end_takes_the_ball_s_volume() {
    fixes();
    let (a, r1, r) = (0.2, 3.0, 0.8);
    for (lean, steep) in [(0.1, 0.3), (0.1, 4.0), (0.5, 1.0), (0.5, 30.0)] {
        let plate = leaning_plate([0.0, 7.0], [-10.0, 0.0], [lean, 0.0]);
        let wall = leaning_plate([a + r1, 7.0], [0.0, 10.0], [lean, 0.0]);
        let b = boolean(plate, wall, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&b, [a + r1, 0.0, (LENGTH + lean * (a + r1)) / 2.0]);
        blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
        // past x = a the end lies at `lean a + steep (x - a)`, up to the plate's other end
        let low = lean * a;
        let far = a + (0.8 * LENGTH / steep).min(8.0);
        let corners = [
            [a, -11.0, low],
            [far, -11.0, low + steep * (far - a)],
            [8.0, -11.0, low + steep * (far - a)],
            [8.0, -11.0, -5.0],
            [a, -11.0, -5.0],
        ];
        let sides: Vec<Curve> = (0..5)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 5],
            })
            .collect();
        let up = [0.0, 1.0, 0.0];
        let wedge = extrude(&sides, up, 22.0, 0.0, DraftCorner::default(), true).unwrap();
        let b = boolean(b, wedge, BooleanOp::Subtract).unwrap().unwrap();
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("lean {lean} steep {steep}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "lean {lean} steep {steep}: {report}");
        let got = before - b.volume(1e-9).unwrap();
        let end = |x: f64| {
            if x <= a {
                lean * x
            } else {
                low + steep * (x.min(far) - a)
            }
        };
        let want = removed_between_leaning_ends((a, r1, r), true, |x| LENGTH - end(x));
        assert!(
            (got - want).abs() < 1e-5,
            "lean {lean} steep {steep}: took {got}, by hand {want}"
        );
    }
}

/// The section area a chamfer at equal distances `d` at the wall's foot adds (the wedge square,
/// so its feet are those of the point a distance `d` from both faces), the strip flat for `a`
/// and then a convex round of radius `r1` (centre (a, -r1)): the triangle `d^2 / 2` while the
/// floor's foot stays on the flat. Past it the chamfer runs on onto the rim's round, as a round
/// rolls (#3465): its feet are those of the point P = (d, c) a distance d from the wall and
/// r1 + d from the round's axis, (d - a)^2 + (c + r1)^2 = (r1 + d)^2, so it runs from (0, c) on
/// the wall to F = centre + r1 (P - centre) / (r1 + d) on the round. The region under it is the
/// polygon (0, 0), (0, c), F, (a, 0) less the round's segment between F and (a, 0), whose angle
/// at the centre is that of F from the vertical.
fn chamfer_added_area(a: f64, r1: f64, d: f64) -> f64 {
    if d <= a {
        return 0.5 * d * d;
    }
    let c = (det::powi(r1 + d, 2) - det::powi(d - a, 2)).sqrt() - r1;
    let s = r1 / (r1 + d);
    let (fx, fy) = (a + s * (d - a), -r1 + s * (c + r1));
    // shoelace over (0, 0), (0, c), F, (a, 0)
    let polygon = 0.5 * (fx * c + a * fy);
    let angle = det::atan2(fx - a, fy + r1);
    polygon - 0.5 * r1 * r1 * (angle - det::sin(angle))
}

#[test]
fn the_chamfer_area_oracle_agrees_with_a_polygon() {
    // the closed form against a fine polygon of the same boundary: the wall, the flat, the
    // rim's round from its top to the chamfer's foot, and the chamfer back to the wall
    for &(a, r1, d) in &[
        (1.0_f64, 2.0_f64, 1.5_f64),
        (1.0, 2.0, 2.0),
        (1.0, 2.0, 3.0),
        (0.5, 1.0, 2.0),
    ] {
        let c = (det::powi(r1 + d, 2) - det::powi(d - a, 2)).sqrt() - r1;
        let s = r1 / (r1 + d);
        let end = det::atan2(-r1 + s * (c + r1) + r1, a + s * (d - a) - a);
        let mut pts = vec![(0.0, c), (0.0, 0.0), (a, 0.0)];
        let n = 20000;
        for i in 1..=n {
            let t = PI / 2.0 + (end - PI / 2.0) * f64::from(i) / f64::from(n);
            pts.push((a + r1 * det::cos(t), -r1 + r1 * det::sin(t)));
        }
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        let polygon = twice.abs() / 2.0;
        let closed = chamfer_added_area(a, r1, d);
        assert!(
            (polygon - closed).abs() < 1e-6,
            "{a} {r1} {d}: {polygon} vs {closed}"
        );
    }
}

/// #3465: a chamfer at the wall's foot past the flat rolls on onto the rim's round, as the
/// round does (`full_length_rollover_builds`): its floor's contact line carries on across the
/// smooth edge where the flat runs into the round. It was trimmed flush where the flat ends,
/// as if the strip ended at a sharp rim (the section area `d a - a^2 / 2`, short of the
/// closed form). Built valid, its volume the closed form, within the flat (0.8) and past it.
#[test]
fn a_chamfer_past_the_flat_rolls_onto_the_rim_s_round() {
    fixes();
    let (w, r1) = (3.0, 2.0);
    for d in [0.8, 1.5, 2.0, 3.0] {
        let b = step(w);
        let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
        let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("d {d}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {report}");
        let v = b.volume(1e-9).unwrap();
        let step = (10.0 + w) * 5.0 * LENGTH + 10.0 * 10.0 * LENGTH;
        let e =
            step - LENGTH * r1 * r1 * (1.0 - PI / 4.0) + LENGTH * chamfer_added_area(w - r1, r1, d);
        assert!((v - e).abs() < 1e-6, "d {d}: {v}, expected {e}");
    }
}

/// The points of the rim's round (radius `r1`, centre (a, -r1)) from its start (a, 0) round to the
/// ball's contact `f`, and the area under it, the flat, the wall and `curve` from `f` back to the
/// wall: a polygon's, by the shoelace rule.
fn area_under(a: f64, r1: f64, f: (f64, f64), curve: &[(f64, f64)]) -> f64 {
    let end = det::atan2(f.1 + r1, f.0 - a);
    let n = 40_000;
    let mut pts = vec![(0.0, 0.0), (a, 0.0)];
    for i in 1..=n {
        let t = PI / 2.0 + (end - PI / 2.0) * f64::from(i) / f64::from(n);
        pts.push((a + r1 * det::cos(t), -r1 + r1 * det::sin(t)));
    }
    pts.extend_from_slice(curve);
    let twice: f64 = (0..pts.len())
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            p.0 * q.1 - q.0 * p.1
        })
        .sum();
    twice.abs() / 2.0
}

/// The feet of the ball of radius `r` past the flat: on the wall and on the rim's round, with its
/// centre (`added_area`'s).
fn rolled_feet(a: f64, r1: f64, r: f64) -> [(f64, f64); 3] {
    let c = (det::powi(r + r1, 2) - det::powi(r - a, 2)).sqrt() - r1;
    let s = r1 / (r1 + r);
    [(0.0, c), (a + s * (r - a), -r1 + s * (c + r1)), (r, c)]
}

/// The section area a curvature round `r` past the flat adds, from its definition: between the
/// ball's feet `F_0`, `F_1` the curve
/// `(1-t)^3 (F_0 + e_0 V_0 + e_0^2 K_0) + t^3 (F_1 + e_1 V_1 + e_1^2 K_1)`, over `(1-t)^3 + t^3`,
/// with `e_0 = -t / (1 - w + w t)` and `e_1 = (t - 1) / (1 - w t)`. `V` is how the foot moves as the
/// radius grows (by `r` of it, read off the feet of two balls a hair apart), and `K` the bend of the
/// face under it: 0 on the wall, `V^2 / (2 r1)` towards the rim's axis on its round. `w` is the
/// weight at which the curve between two planes at the feet's angle has the area under the ball's
/// arc: there `F_i + e_i V_i` slides along the plane, `V` as long as the foot is from the edge.
fn curvature_added_area(a: f64, r1: f64, r: f64) -> f64 {
    type P = (f64, f64);
    let curve = |[f0, f1]: [P; 2], [v0, v1]: [P; 2], [k0, k1]: [P; 2], w: f64, n: u32| -> Vec<P> {
        let at = |i: u32| {
            let t = 1.0 - f64::from(i) / f64::from(n);
            let (p, q) = (det::powi(1.0 - t, 3), det::powi(t, 3));
            let (d, e) = (-t / (1.0 - w + w * t), (t - 1.0) / (1.0 - w * t));
            let one = |f0: f64, v0: f64, k0: f64, f1: f64, v1: f64, k1: f64| {
                (p * (f0 + d * v0 + d * d * k0) + q * (f1 + e * v1 + e * e * k1)) / (p + q)
            };
            (
                one(f0.0, v0.0, k0.0, f1.0, v1.0, k1.0),
                one(f0.1, v0.1, k0.1, f1.1, v1.1, k1.1),
            )
        };
        (0..=n).map(at).collect()
    };
    let [f0, f1, c] = rolled_feet(a, r1, r);
    let h = r * 1e-4;
    let (more, less) = (rolled_feet(a, r1, r + h), rolled_feet(a, r1, r - h));
    let v = [0, 1].map(|i| {
        let (p, q): (P, P) = (more[i], less[i]);
        ((p.0 - q.0) / 2e-4, (p.1 - q.1) / 2e-4)
    });
    let bend = (v[1].0 * v[1].0 + v[1].1 * v[1].1) / (2.0 * r1 * r1);
    let k = [(0.0, 0.0), ((a - f1.0) * bend, (-r1 - f1.1) * bend)];
    // the weight: two planes at half angle `u` between the ball's radii, the feet 1 from the edge
    let dot = ((f0.0 - c.0) * (f1.0 - c.0) + (f0.1 - c.1) * (f1.1 - c.1)) / (r * r);
    let u = det::acos(dot) / 2.0;
    let (s, z) = (det::sin(u), det::cos(u));
    let radius = z / s; // the ball's, its feet 1 from the edge
    let under_arc = radius - u * radius * radius;
    let planes = [(-z, s), (z, s)];
    let under = |w: f64| {
        let pts = curve(planes, planes, [(0.0, 0.0); 2], w, 2000);
        let twice: f64 = pts
            .windows(2)
            .map(|p| p[0].0 * p[1].1 - p[1].0 * p[0].1)
            .sum();
        twice.abs() / 2.0
    };
    // the more weight, the closer the curve runs to the edge
    let (mut low, mut high) = (-3.0, 0.999);
    assert!(under(low) > under_arc && under(high) < under_arc);
    for _ in 0..60 {
        let w = 0.5 * (low + high);
        if under(w) > under_arc {
            low = w;
        } else {
            high = w;
        }
    }
    area_under(a, r1, f1, &curve([f0, f1], v, k, low, 40_000))
}

/// How wide a chord round has to be for the ball of radius `r` past the flat: its feet's distance.
fn chord_of(a: f64, r1: f64, r: f64) -> f64 {
    let [f0, f1, _] = rolled_feet(a, r1, r);
    det::hypot(f0.0 - f1.0, f0.1 - f1.1)
}

/// The section area each kind of blend adds past the flat with the feet of the ball of radius `r`.
fn blend_added_area(kind: Blend, a: f64, r1: f64, r: f64) -> f64 {
    match kind {
        Blend::Round | Blend::Chord => added_area(a, r1, r),
        Blend::Chamfer => chamfer_added_area(a, r1, r),
        Blend::Curvature => curvature_added_area(a, r1, r),
    }
}

/// #38792: a curvature round and a chord round past the flat roll on over the rim's round as the
/// constant round does. The feet are the ball's, and the chord round is the constant round whose
/// feet lie its width apart. Each has its section's area times the length, 2 %, 15 %, 35 % and
/// 100 % past the flat.
#[test]
fn curvature_and_chord_rounds_past_the_flat_roll_onto_the_rim_s_round() {
    fixes();
    let (w, r1) = (8.0, 3.0);
    let a = w - r1;
    for past in [1.02, 1.15, 1.35, 2.0] {
        let r = a * past;
        for (kind, size) in [(Blend::Curvature, r), (Blend::Chord, chord_of(a, r1, r))] {
            let b = step(w);
            let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
            blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
            let before = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
            blend(&b, kind, &[e], &[size], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{kind:?} {size}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{kind:?} {size}: {report}");
            let added = b.volume(1e-9).unwrap() - before;
            let expected = LENGTH * blend_added_area(kind, a, r1, r);
            assert!(
                (added - expected).abs() < 1e-4,
                "{kind:?} {size}: adds {added}, expected {expected}"
            );
        }
    }
}

/// [`solidcore_ops::carry_on`]'s operations straight on ops bodies, as far as a blend built between
/// its edge's ends needs them: keeping what stands over the face's outline fails unless a test gives it.
#[derive(Default)]
struct Steps {
    /// The carried face's outline, where a test keeps what stands over it.
    outline: Option<(Plane, Region2)>,
    /// The asked body, its edge and how far the blend reaches, where the holes in its bosses are read.
    beside: Option<(Body, usize, f64)>,
}

impl CarryOnOps for Steps {
    type Body = Body;
    type Error = Error;

    fn extrude(
        &self,
        plane: &Plane,
        regions: &[Region2],
        from: f64,
        to: f64,
    ) -> Result<Vec<Body>, Error> {
        extrude_planar_regions(plane, regions, from, to).map(|b| vec![b])
    }

    fn cylinder(&self, _: Vec3, _: Vec3, _: f64, _: f64) -> Result<Body, Error> {
        Err(Error::Argument)
    }

    fn box_solid(&self, min: Vec3, max: Vec3) -> Result<Body, Error> {
        let size = max - min;
        make_box([min.x, min.y, min.z], [size.x, size.y, size.z])
    }

    fn boolean(&self, a: &Body, b: &Body, op: CarryOnBool) -> Result<Option<Body>, Error> {
        let op = match op {
            CarryOnBool::Union => BooleanOp::Union,
            CarryOnBool::Cut => BooleanOp::Subtract,
            CarryOnBool::Intersect => BooleanOp::Intersect,
        };
        boolean(a.copy()?, b.copy()?, op)
    }

    fn closing(
        &self,
        _: &[Lids],
        close: impl FnOnce() -> Result<Option<Body>, Error>,
    ) -> Result<Option<Body>, Error> {
        close()
    }

    fn raised(&self, _: &CarriedFace) -> Result<Raised, Error> {
        Ok(Raised::default())
    }

    fn face_sheet(&self, _: &CarriedFace) -> Result<(Body, Raised), Error> {
        Ok((make_box([0.0; 3], [1.0; 3])?, Raised::default()))
    }

    fn pieces(&self, _: &Body) -> Result<Vec<Body>, Error> {
        Err(Error::Argument)
    }

    fn faces_sheet(&self, _: &[usize]) -> Result<Body, Error> {
        Err(Error::Argument)
    }

    fn thicken_both_sides(&self, _: &Body, thickness: f64) -> Result<Body, Error> {
        let (plane, outline) = self.outline.as_ref().ok_or(Error::Argument)?;
        extrude_planar_regions(plane, std::slice::from_ref(outline), -thickness, thickness)
    }

    fn exact_bounds(&self, b: &Body) -> Result<Aabb3, Error> {
        let (min, max) = b.bounds()?;
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        Ok(Aabb3 {
            min: v(min),
            max: v(max),
        })
    }

    fn volume(&self, b: &Body) -> Result<f64, Error> {
        b.volume(1e-9)
    }

    fn closed(&self, b: Body) -> Result<Body, Error> {
        let valid = b.check(CheckLevel::All)?.is_valid();
        valid.then_some(b).ok_or(Error::Argument)
    }

    fn keeps_features(&self, made: &Body) -> Result<bool, Error> {
        let Some((asked, edge, reach)) = &self.beside else {
            return Ok(true);
        };
        lost_beside(asked, &asked.own_order(), *edge, *reach, made).map(|lost| lost.is_none())
    }

    fn rolled_off_other_face(&self, _: &CarriedFace, _: &Body, _: &Body) -> Result<bool, Error> {
        Ok(false)
    }

    fn carried_face_survives(&self, _: &CarriedFace, _: &Body, _: bool) -> Result<bool, Error> {
        Ok(true)
    }
}

/// Whether a blend of `kind` keeps its section where its contact passes the strip's flat.
fn section(kind: Blend) -> PastTurn {
    match kind {
        Blend::Round | Blend::Chamfer => PastTurn::SameSection,
        Blend::Curvature | Blend::Chord => PastTurn::OtherSection,
    }
}

/// The strip of width `w` beside a wall `LENGTH` long, with its rim rounded `r1`: it runs on past the
/// wall's ends by `ends`, with nothing beside it there.
fn longer_strip(w: f64, r1: f64, [low, high]: [f64; 2]) -> Body {
    let base = make_box([0.0, -5.0, -low], [w, 5.0, LENGTH + low + high]).unwrap();
    let wall = make_box([-10.0, -5.0, 0.0], [10.0, 15.0, LENGTH]).unwrap();
    let b = boolean(base, wall, BooleanOp::Union).unwrap().unwrap();
    let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
    b
}

/// #38792: the strip runs on past the wall's ends, 3 at both or at one of them. At such an end the
/// kernel finds no corner for a blend that rolls over the rim's round, and the blend carried on with
/// the strip was kept only as far as the flat. It is built between the wall's ends instead, and each
/// kind has its section's area times the wall's length.
#[test]
fn blends_past_the_flat_on_a_strip_longer_than_the_wall_roll_onto_the_rim_s_round() {
    fixes();
    let (w, r1) = (8.0, 3.0);
    let a = w - r1;
    for ends in [[3.0, 3.0], [3.0, 0.0]] {
        for past in [1.02, 1.15, 1.35] {
            let r = a * past;
            for kind in [Blend::Round, Blend::Chamfer, Blend::Curvature, Blend::Chord] {
                let size = if kind == Blend::Chord {
                    chord_of(a, r1, r)
                } else {
                    r
                };
                let what = format!("{kind:?} {size}, the strip {ends:?} longer");
                let b = longer_strip(w, r1, ends);
                let foot = [0.0, 0.0, LENGTH / 2.0];
                let build = |b: &Body| {
                    let b = b.copy()?;
                    let e = edge_at(&b, foot);
                    blend(&b, kind, &[e], &[size], &[], Corners::Filled)?;
                    Ok(b)
                };
                assert!(build(&b).is_err(), "{what}: built without carrying on");
                let found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
                let made = carry_on(&Steps::default(), &b, &found, 30.0, section(kind), build)
                    .unwrap_or_else(|err| panic!("{what}: {err:?}"))
                    .unwrap_or_else(|| panic!("{what}: refused"))
                    .body;
                let report = made.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{what}: {report}");
                let added = made.volume(1e-9).unwrap() - b.volume(1e-9).unwrap();
                let expected = LENGTH * blend_added_area(kind, a, r1, r);
                assert!(
                    (added - expected).abs() < 1e-4,
                    "{what}: adds {added}, expected {expected}"
                );
            }
        }
    }
}

/// solidcraft#2269: a tower 10 wide on a block, its side foot chamfered `c`, and then its front foot
/// blended wider than that. The front foot's edge runs out over the chamfer and ends `c` past the
/// tower's corner, on the chamfer's slope, which leans in over the tower's front. A slab that ends on
/// that slope carries the front on nowhere, and one square to the edge does.
///
/// The blend has its whole section along the tower's front. At the chamfer it ends on the slope up to
/// `c` over the block, then flush with the tower's side: `u` over the block it is `w(u)` wide and
/// reaches `c - u` past the corner, which adds the integral of `(c - u) w(u)` over u in `[0, c]`.
#[test]
fn a_foot_s_blend_runs_on_past_a_smaller_chamfer_of_the_next_foot() {
    fixes();
    let foot = [15.0, 15.0, 15.0];
    for (c, r) in [(1.0, 2.0), (1.0, 5.0), (0.3, 2.0)] {
        let block = make_box([0.0; 3], [30.0, 30.0, 15.0]).unwrap();
        let tower = make_box([10.0, 15.0, 10.0], [10.0, 15.0, 30.0]).unwrap();
        let b = boolean(block, tower, BooleanOp::Union).unwrap().unwrap();
        let side = edge_at(&b, [10.0, 22.5, 15.0]);
        blend(&b, Blend::Chamfer, &[side], &[c], &[], Corners::Filled).unwrap();
        // the tower's front y = 15 with the chamfer's end beside it, x across and z up
        let front = Plane {
            origin: Vec3::new(0.0, 15.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let corners = [
            [10.0 - c, 15.0],
            [20.0, 15.0],
            [20.0, 40.0],
            [10.0, 40.0],
            [10.0, 15.0 + c],
        ];
        let outline = Region2 {
            outer: Loop2::polygon(&corners.map(|[x, z]| Vec2::new(x, z))),
            holes: vec![],
        };
        let steps = Steps {
            outline: Some((front, outline)),
            ..Steps::default()
        };
        for kind in [Blend::Round, Blend::Chamfer] {
            let what = format!("{kind:?} {r} beside a chamfer {c}");
            let build = |b: &Body| {
                let b = b.copy()?;
                let e = edge_at(&b, foot);
                blend(&b, kind, &[e], &[r], &[], Corners::Filled)?;
                Ok(b)
            };
            assert!(build(&b).is_err(), "{what}: built without carrying on");
            // the tower's front carried on, down into the block, not the block's top
            let mut found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
            found.retain(|face| face.across[2].abs() > 0.5);
            let made = carry_on(&steps, &b, &found, 30.0, section(kind), build)
                .unwrap_or_else(|err| panic!("{what}: {err:?}"))
                .unwrap_or_else(|| panic!("{what}: refused"))
                .body;
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            // u = c t^2, as the round's width has a square root at u = 0
            let past = |t: f64| {
                let u = c * t * t;
                let width = match kind {
                    Blend::Round => r - (r * r - (r - u).powi(2)).max(0.0).sqrt(),
                    _ => r - u,
                };
                (c - u) * width * 2.0 * c * t
            };
            let n = 2000;
            let inner: f64 = (1..n)
                .map(|i| f64::from(2 + i % 2 * 2) * past(f64::from(i) / f64::from(n)))
                .sum();
            let past = (past(0.0) + inner + past(1.0)) / (3.0 * f64::from(n));
            let section = match kind {
                Blend::Round => r * r * (1.0 - PI / 4.0),
                _ => r * r / 2.0,
            };
            let added = made.volume(1e-9).unwrap() - b.volume(1e-9).unwrap();
            let expected = 10.0 * section + past;
            assert!(
                (added - expected).abs() < 1e-6,
                "{what}: adds {added}, expected {expected}"
            );
        }
    }
}

/// #38792: a slot 2 wide in that strip, from 4 off the wall out through the rim, lies in the blend's
/// way over the rim's round, so the blend isn't built between the wall's ends either.
#[test]
fn a_blend_past_the_flat_is_not_built_over_a_slot_in_a_strip_longer_than_the_wall() {
    fixes();
    let (w, r1, r) = (8.0, 3.0, 5.75);
    let b = longer_strip(w, r1, [3.0, 3.0]);
    let slot = make_box([4.0, -3.0, 4.0], [10.0, 4.0, 2.0]).unwrap();
    let b = boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap();
    let foot = [0.0, 0.0, LENGTH / 2.0];
    for kind in [Blend::Round, Blend::Chamfer, Blend::Curvature] {
        let build = |b: &Body| {
            let b = b.copy()?;
            let e = edge_at(&b, foot);
            blend(&b, kind, &[e], &[r], &[], Corners::Filled)?;
            Ok(b)
        };
        let found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
        let made = carry_on(&Steps::default(), &b, &found, 30.0, section(kind), build);
        assert!(
            !matches!(made, Ok(Some(_))),
            "{kind:?}: built over the slot"
        );
    }
}

/// solidcraft#43090: a boss of radius 0.5 stands 1 high beside the foot, on the strip or on the wall, with
/// a blind hole of radius 0.25 in its top. The blend is made with such holes left to the caller, as
/// SolidCraft makes it with a face carried on ([`with_bores_unread`]), and fills the hole between the
/// wall's ends: the strip gives way. Without the hole the blend covers the boss, and adds its section times
/// the wall's length less the boss, `pi / 4`.
#[test]
fn a_blend_past_the_flat_that_fills_a_hole_in_a_boss_gives_way() {
    fixes();
    let (w, r1) = (8.0, 3.0);
    let foot = [0.0, 0.0, LENGTH / 2.0];
    // a cylinder off the strip, or off the wall, from `from` to `to` over it
    let stands = |on_strip: bool, radius: f64, from: f64, to: f64| {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let z = Vec3::new(0.0, 0.0, 1.0);
        let plane = Plane {
            origin: if on_strip {
                Vec3::new(1.5, 0.0, 5.0)
            } else {
                Vec3::new(0.0, 1.5, 5.0)
            },
            x: if on_strip { z } else { y },
            y: if on_strip { x } else { z },
        };
        let circle = Region2 {
            outer: Loop2::circle(Vec2::new(0.0, 0.0), radius),
            holes: vec![],
        };
        extrude_planar_regions(&plane, &[circle], from, to).unwrap()
    };
    for on_strip in [true, false] {
        let boss = stands(on_strip, 0.5, -1.0, 1.0);
        let bossed = boolean(longer_strip(w, r1, [3.0, 3.0]), boss, BooleanOp::Union);
        let bossed = bossed.unwrap().unwrap();
        let hole = stands(on_strip, 0.25, 0.5, 9.0);
        let bored = boolean(bossed.copy().unwrap(), hole, BooleanOp::Subtract);
        let bored = bored.unwrap().unwrap();
        for r in [5.75, 6.75] {
            for kind in [Blend::Round, Blend::Curvature] {
                let build = |b: &Body| {
                    let b = b.copy()?;
                    let e = edge_at(&b, foot);
                    with_bores_unread(|| {
                        blend(&b, kind, &[e], &[r], &[], Corners::Filled).map(drop)
                    })?;
                    Ok(b)
                };
                let carried = |b: &Body| {
                    let edge = edge_at(b, foot);
                    let mut found = carried_faces(b, edge, r).unwrap();
                    // the wall is carried on too, which `Steps` can't
                    found.retain(|c| c.turn.is_some());
                    assert_eq!(found.len(), 1);
                    let steps = Steps {
                        beside: Some((b.copy().unwrap(), edge, r)),
                        ..Steps::default()
                    };
                    carry_on(&steps, b, &found, 30.0, section(kind), build)
                };
                let what = format!("{kind:?} {r}, the boss on the strip: {on_strip}");
                let made = carried(&bossed).unwrap_or_else(|e| panic!("{what}: {e:?}"));
                let made = made.unwrap_or_else(|| panic!("{what}: refused with no hole"));
                let added = made.body.volume(1e-9).unwrap() - bossed.volume(1e-9).unwrap();
                let expected = LENGTH * blend_added_area(kind, w - r1, r1, r) - PI / 4.0;
                assert!(
                    (added - expected).abs() < 1e-4,
                    "{what}: adds {added}, expected {expected}"
                );
                assert!(
                    matches!(carried(&bored), Ok(None)),
                    "{what}: the hole was filled"
                );
            }
        }
    }
}

/// A cylinder of `radius` along x, its axis at `(y, z)`, from x = -20 to 20.
fn along_x(y: f64, z: f64, radius: f64) -> Body {
    let plane = Plane {
        origin: Vec3::new(0.0, y, z),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let circle = Region2 {
        outer: Loop2::circle(Vec2::new(0.0, 0.0), radius),
        holes: vec![],
    };
    extrude_planar_regions(&plane, &[circle], -20.0, 20.0).unwrap()
}

/// #38792: a hole of radius 0.02 along the wall's normal, 0.03 under the strip's flat, comes out on the
/// rim's round where a blend of 10 rolls on over it (its contact lies 5 + 3 / 13 * 5 = 6.15 off the wall,
/// the hole's mouth 5 + sqrt(9 - 2.97^2) = 5.42). The strip gives way, where its blend was cut off at the
/// end of its flat with a ledge if the edge ran the way that gives the strip first. So it goes whichever
/// body is made first and whichever face is tried first, and with the strip alone, also as long as the
/// wall.
#[test]
fn a_blend_past_the_flat_that_a_hole_stops_gives_way_whichever_face_comes_first() {
    fixes();
    let (w, r1, r) = (8.0, 3.0, 10.0);
    let foot = [0.0, 0.0, LENGTH / 2.0];
    for ends in [[3.0, 3.0], [0.0, 0.0]] {
        for wall_first in [false, true] {
            let [low, high] = ends;
            let strip = make_box([0.0, -5.0, -low], [w, 5.0, LENGTH + low + high]).unwrap();
            let wall = make_box([-10.0, -5.0, 0.0], [10.0, 15.0, LENGTH]).unwrap();
            let [one, two] = if wall_first {
                [wall, strip]
            } else {
                [strip, wall]
            };
            let b = boolean(one, two, BooleanOp::Union).unwrap().unwrap();
            let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
            blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
            let hole = along_x(-0.03, 6.0, 0.02);
            let b = boolean(b, hole, BooleanOp::Subtract).unwrap().unwrap();
            for kind in [Blend::Round, Blend::Chamfer, Blend::Curvature] {
                let build = |b: &Body| {
                    let b = b.copy()?;
                    let e = edge_at(&b, foot);
                    blend(&b, kind, &[e], &[r], &[], Corners::Filled)?;
                    Ok(b)
                };
                let mut found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
                assert_eq!(found.iter().filter(|c| c.turn.is_some()).count(), 1);
                for strip_first in [true, false] {
                    found.sort_by_key(|c| c.turn.is_some() != strip_first);
                    // the wall alone is carried on beside a strip as long as it, which `Steps` can't
                    let tried = if low > 0.0 { &found[..] } else { &found[..1] };
                    if tried.iter().all(|c| c.turn.is_none()) {
                        continue;
                    }
                    let made = carry_on(&Steps::default(), &b, tried, 30.0, section(kind), build);
                    assert!(
                        matches!(made, Ok(None)),
                        "{kind:?}, the strip {ends:?} longer, the wall made first: {wall_first}, \
                         the strip tried first: {strip_first}: {}",
                        made.map_or_else(|e| format!("{e:?}"), |_| "built".to_owned())
                    );
                }
            }
        }
    }
}

/// #38792: a hole of radius 0.4 down into the strip, 3 off the wall, stops each blend of the foot, so
/// that only the one cut off at the end of the strip's flat, 5 off, is left. For a round that is right
/// as long as it is thinner there than a hair, 1e-5 of the 30 or so it is kept within: at `past` times 5
/// it stands `(5 past - 5)^2 / (10 past)` over the flat's end, 6e-5 at 1.005 and 1e-3 at 1.02. It is never
/// right for a curvature round, whose section jumps by 1.72 where the contact passes on to the rim's
/// round (on the flat its area is the ball's; the one kept was 52 short on a wall 30 long), nor for a
/// chord round, whose radius changes at once.
#[test]
fn only_a_blend_that_keeps_its_section_is_cut_off_just_past_the_flat() {
    fixes();
    let (w, r1) = (8.0, 3.0);
    let a = w - r1;
    let foot = [0.0, 0.0, LENGTH / 2.0];
    let near = a * 1.0003;
    let jump = curvature_added_area(a, r1, near) - near * near * (1.0 - PI / 4.0);
    assert!((jump - 1.72).abs() < 0.01, "{jump}");
    let hole = {
        let plane = Plane {
            origin: Vec3::new(3.0, 0.0, 5.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, -1.0),
        };
        let circle = Region2 {
            outer: Loop2::circle(Vec2::new(0.0, 0.0), 0.4),
            holes: vec![],
        };
        extrude_planar_regions(&plane, &[circle], -20.0, 2.0).unwrap()
    };
    let b = longer_strip(w, r1, [0.0, 0.0]);
    let b = boolean(b, hole.copy().unwrap(), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for (past, thin) in [(1.0003, true), (1.005, true), (1.02, false), (1.05, false)] {
        let r = a * past;
        for kind in [Blend::Round, Blend::Curvature, Blend::Chord] {
            let size = if kind == Blend::Chord {
                chord_of(a, r1, r)
            } else {
                r
            };
            let build = |b: &Body| {
                let b = b.copy()?;
                let e = edge_at(&b, foot);
                blend(&b, kind, &[e], &[size], &[], Corners::Filled)?;
                Ok(b)
            };
            let mut found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
            // the wall is carried on too, which `Steps` can't
            found.retain(|c| c.turn.is_some());
            assert_eq!(found.len(), 1);
            let made = carry_on(&Steps::default(), &b, &found, 30.0, section(kind), build);
            let what = format!("{kind:?}, {past} times the flat");
            if kind == Blend::Round && thin {
                // kept as far as the flat, which goes on to the step that `Steps` hasn't
                assert!(
                    matches!(&made, Err(e) if e.what == "thickening the flat face's sheet"),
                    "{what}: gave way"
                );
            } else {
                assert!(matches!(made, Ok(None)), "{what}: cut off at the flat");
            }
        }
    }
}

/// #38792: the wall leans 15 degrees over a strip as long as it and made with it in one piece, and
/// a curvature round 2 % past the flat, 5.1 * cos 15 / (1 + sin 15), doesn't build on it by itself,
/// though it does at 1 % and 5 %. Nor does it between the wall's ends, which are the body's. The one cut
/// off at the end of the flat was 43.15 mm^3 short on a wall 30 long: it gives way.
#[test]
fn a_curvature_round_past_the_flat_beside_a_leaning_wall_is_not_cut_off() {
    fixes();
    let (sin, cos) = (det::sin(PI / 12.0), det::cos(PI / 12.0));
    // the wall's top corner, 5 + 3 tan(half the turn there) up it, and the round of 3 on it
    let tall = 5.0 + 3.0 * (cos / (1.0 - sin));
    let top = [tall * sin, tall * cos];
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let corners = [
        [14.0, -10.0],
        [14.0, 0.0],
        [0.0, 0.0],
        top,
        [-16.0, top[1]],
        [-16.0, -10.0],
    ];
    let profile = Region2 {
        outer: Loop2::polygon(&corners.map(|[x, y]| Vec2::new(x, y))),
        holes: vec![],
    };
    let b = extrude_planar_regions(&plane, &[profile], 0.0, 30.0).unwrap();
    let e = edge_at(&b, [top[0], top[1], 15.0]);
    blend(&b, Blend::Round, &[e], &[3.0], &[], Corners::Filled).unwrap();
    let foot = [0.0, 0.0, 15.0];
    for past in [1.01, 1.02, 1.05] {
        let r = 5.0 * past * cos / (1.0 + sin);
        let build = |b: &Body| {
            let b = b.copy()?;
            let e = edge_at(&b, foot);
            blend(&b, Blend::Curvature, &[e], &[r], &[], Corners::Filled)?;
            Ok(b)
        };
        let mut found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
        found.retain(|c| c.turn.is_some());
        assert_eq!(found.len(), 1);
        let made = carry_on(
            &Steps::default(),
            &b,
            &found,
            60.0,
            PastTurn::OtherSection,
            build,
        );
        assert!(
            matches!(made, Ok(None)),
            "{past}: {}",
            made.map_or_else(|e| format!("{e:?}"), |_| "built".to_owned())
        );
    }
}

/// #38792, #38756: a pin or a block stands on the wall, in the way of a blend of 5.75 along its foot
/// that rolls on over the rim of a strip longer than the wall. A pin 20 high was gone, with no message.
/// Both kinds leave what stands out of them: a chamfer (#43467), and a round, built round it. Each adds
/// its section less what it buries of the pin. The chamfer's front is flat between the ball's two
/// contacts, `foot` from the corner on the wall and `deep` below the strip's flat, `high` along it, so 3
/// from the corner, over the pin's middle, it buries `(foot - 3) / (foot + deep) * high` of it. A pin 1
/// high lies wholly under the chamfer, and partly under the round.
#[test]
fn a_blend_past_the_flat_keeps_the_pins_in_its_way() {
    fixes();
    let (w, r1, r) = (8.0_f64, 3.0_f64, 5.75_f64);
    // The round's ball touches the wall and the rim's round, whose axis is 3 under the strip and
    // `w - r1` from the wall: its centre is `c` up the wall, and between the foot and there the
    // round stands `r - sqrt(r^2 - (y - c)^2)` off the wall at `y`.
    let c = det::sqrt((r + r1) * (r + r1) - (r - (w - r1)) * (r - (w - r1))) - r1;
    // What of a pin `height` high lies in the round: the lesser of the two over its foot, a circle
    // of radius `half` or a square 2 `half` wide about y = 3, by the midpoint rule in `t` for
    // y = 3 + half sin t.
    let in_the_round = |half: f64, square: bool, height: f64| {
        let n = 4000;
        let step = PI / f64::from(n);
        let slices = (0..n).map(|k| {
            let t = (f64::from(k) + 0.5) * step - PI / 2.0;
            let y = 3.0 + half * det::sin(t);
            let off = r - det::sqrt(r * r - (y - c) * (y - c));
            let wide = 2.0 * half * if square { 1.0 } else { det::cos(t) };
            off.min(height) * wide * half * det::cos(t) * step
        });
        slices.sum::<f64>()
    };
    let foot = [0.0, 0.0, LENGTH / 2.0];
    let pin = |radius: f64, height: f64| {
        let plane = Plane {
            origin: Vec3::new(0.0, 3.0, 5.0),
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let circle = Region2 {
            outer: Loop2::circle(Vec2::new(0.0, 0.0), radius),
            holes: vec![],
        };
        extrude_planar_regions(&plane, &[circle], -1.0, height).unwrap()
    };
    let block = || make_box([-1.0, 2.0, 4.0], [21.0, 2.0, 2.0]).unwrap();
    let foot_at = ((r + r1) * (r + r1) - (r - (w - r1)) * (r - (w - r1))).sqrt() - r1;
    let turn = ((r - (w - r1)) / (r + r1)).asin();
    let (deep, high) = (r1 - r1 * turn.cos(), w - r1 + r1 * turn.sin());
    let under = (foot_at - 3.0) / (foot_at + deep) * high;
    // each with what of it lies in the chamfer, and in the round
    for (what, stands, in_chamfer, in_round) in [
        (
            "a pin",
            pin(1.0, 20.0),
            PI * under,
            in_the_round(1.0, false, 20.0),
        ),
        (
            "a thin pin",
            pin(0.3, 20.0),
            0.09 * PI * under,
            in_the_round(0.3, false, 20.0),
        ),
        (
            "a block",
            block(),
            4.0 * under,
            in_the_round(1.0, true, 20.0),
        ),
        (
            "a low pin",
            pin(1.0, 1.0),
            PI,
            in_the_round(1.0, false, 1.0),
        ),
    ] {
        let b = longer_strip(w, r1, [3.0, 3.0]);
        let b = boolean(b, stands, BooleanOp::Union).unwrap().unwrap();
        let before = b.volume(1e-9).unwrap();
        for (kind, buried) in [(Blend::Chamfer, in_chamfer), (Blend::Round, in_round)] {
            let build = |b: &Body| {
                let b = b.copy()?;
                let e = edge_at(&b, foot);
                blend(&b, kind, &[e], &[r], &[], Corners::Filled)?;
                Ok(b)
            };
            let found = carried_faces(&b, edge_at(&b, foot), r).unwrap();
            match carry_on(&Steps::default(), &b, &found, 30.0, section(kind), build) {
                Ok(Some(made)) => {
                    let report = made.body.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{kind:?} over {what}: {report}");
                    let added = made.body.volume(1e-9).unwrap() - before;
                    let expected = LENGTH * blend_added_area(kind, 5.0, r1, r) - buried;
                    assert!(
                        (added - expected).abs() < 1e-4,
                        "{kind:?} over {what}: adds {added}, expected {expected}"
                    );
                }
                _ => panic!("{kind:?}: refused over {what}"),
            }
        }
    }
}

/// #38792: a strip 5 wide with a sharp rim, and further along it a part 8 wide whose rim is rounded 3,
/// so that its flat ends 5 off the wall's plane too. Where that part lies beside the wall (5 of its 10),
/// the strip ends in a smooth turn for the wall's foot. Where it lies past the wall's end, or only
/// touches it, it doesn't: that round is not in the blend's way, and the blend is kept as far as the rim.
#[test]
fn a_smooth_end_further_along_is_not_the_blend_s() {
    fixes();
    for (from, beside) in [(5.0, Some(5.0)), (10.0, None), (15.0, None)] {
        let strip = make_box([0.0, -5.0, -3.0], [5.0, 5.0, 33.0]).unwrap();
        let wider = make_box([4.0, -5.0, from], [4.0, 5.0, 30.0 - from]).unwrap();
        let wall = make_box([-10.0, -5.0, 0.0], [10.0, 15.0, LENGTH]).unwrap();
        let b = boolean(strip, wider, BooleanOp::Union).unwrap().unwrap();
        let b = boolean(b, wall, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&b, [8.0, 0.0, 20.0]);
        blend(&b, Blend::Round, &[e], &[3.0], &[], Corners::Filled).unwrap();
        let foot = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
        let found = carried_faces(&b, foot, 5.75).unwrap();
        let strip = found
            .iter()
            .find(|c| (c.along[0] * c.across[2] - c.along[2] * c.across[0]).abs() > 0.5)
            .expect("the strip is carried on");
        match (strip.turn, beside) {
            (Some([off, start, end]), Some(beside)) => assert!(
                (off - 5.0).abs() < 1e-6 && (end - start - beside).abs() < 1e-6,
                "from {from}: {:?}",
                strip.turn
            ),
            (turn, beside) => assert!(turn.is_none() && beside.is_none(), "from {from}: {turn:?}"),
        }
    }
}

/// #41948: the plate is 60*40*8, the rib adds 5*40*12, its concave unit round adds
/// 40*(1-pi/4), and the blind bore takes 400*pi: `21640 - 410*pi` cubic mm.
/// The round's axis is `(11,y,9)`; only the bore's +X side rolls onto it.
/// Build the bore as the app does: extrude a full circle starting at its `SEAM_ANGLE`,
/// rather than a canonical cylinder whose seam lies on +X, inside the rollover.
fn plate_with_a_rounded_rib_and_bore() -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};

    let plate = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 8.0]).unwrap();
    let rib = make_box([12.0, -20.0, 0.0], [5.0, 40.0, 20.0]).unwrap();
    let b = boolean(plate, rib, BooleanOp::Union).unwrap().unwrap();
    let e = edge_at(&b, [12.0, 0.0, 8.0]);
    blend(&b, Blend::Round, &[e], &[1.0], &[], Corners::Filled).unwrap();
    // SolidCraft's cylinder plan (kernel-api's SEAM_ANGLE); solidcore is standalone.
    let seam = 0.6131;
    let circle = Curve::Arc {
        center: [0.0, 0.0, 4.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: seam,
        end: seam + 2.0 * PI,
    };
    let bore = extrude(
        &[circle],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let b = boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap();
    let before = b.volume(1e-9).unwrap();
    let expected = 21640.0 - 410.0 * PI;
    assert!(
        (before - expected).abs() < 1e-5,
        "{before} against {expected}"
    );
    b
}

/// The adapter chamfers a copy, resolving the pick on that copy, inside
/// `session::settling_crossings`. Keep that sequence for rolled and flat controls alike.
/// The pick names the whole top bore rim, including its +X side beside the round;
/// the canonical cylinder's midpoint at -X was never the rollover's location.
fn chamfer_bore(b: &Body, a: f64, down: f64, turn: bool) -> Body {
    use solidcore_ops::{chamfer_sides_facing, ChamferSecond};

    let made = b.copy().unwrap();
    let at = if turn {
        [0.0, 8.0, -10.0]
    } else {
        [0.0, 10.0, 8.0]
    };
    let up = if turn {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let e = edge_at(&made, at);
    session::settling_crossings(|| {
        chamfer_sides_facing(&made, &[e], a, ChamferSecond::Distance(down), up)
    })
    .unwrap_or_else(|err| panic!("asked top {a}, down {down}, turned {turn}: {err:?}"));
    made
}

/// The volume removed by the existing fixed-offset chamfer, derived independently of the
/// kernel. Write `R=10+a`, `K=1+b`, `q=R*cos(t)-11`, `h=sqrt(K*K-q*q)`.
/// Where `q>0`, the spine is `(R*cos(t), R*sin(t), 9-h)`, its bore foot is
/// `B=(10*cos(t),10*sin(t),9-h)` and its round foot is
/// `U=(11+q/K,R*sin(t),9-h/K)`. Else the feet are on the original plane and bore.
///
/// Project the chord `B+v*(U-B)` onto xy. Put `L=11*(1-1/K)`, `A=R/K-10`.
/// Its Jacobian is `J0+v*J1`, with `J0=10*((L+A*c)*c+a*s*s)` and
/// `J1=a*(L*c+A)`. Its depth below z=8 is `H-v*Z`, with `H=h-1`, `Z=h*(1-1/K)`.
/// Integrating v from 0 to 1 gives `H*J0+(H*J1-Z*J0)/2-Z*J1/3`.
/// The original round above z=8 adds the integral of `G(Ux)*Uy'`, by Green's theorem,
/// where `G(11+x)=x-(x*sqrt(1-x*x)+asin(x))/2`. This yields `rolled(t)` below.
///
/// On the plane, integrating the triangle with the radial Jacobian gives
/// `a*b*(10/2+a/6)` per radian. Thus the total cut is
/// `2*((pi-t0)*flat + integral(rolled(t),0,t0))`, `t0=acos(11/R)`.
/// For a<=1 the whole cut is `pi*a*b*(10+a/3)` (Pappus's theorem).
/// Simpson quadrature evaluates this hand-derived integral, not kernel output. For the
/// tested a<=2, 1.2<=b<=3.9, `h>2`, `q/K<1/2`, `R<=12` bound the integrand's fourth
/// derivative by `1e12`; 8192 panels give error below `3e-8` cubic mm.
fn bore_rollover_removed_volume(a: f64, b: f64) -> f64 {
    let flat = a * b * (5.0 + a / 6.0);
    if a <= 1.0 {
        return 2.0 * PI * flat;
    }
    let radius = 10.0 + a;
    let offset_radius = 1.0 + b;
    let limit = det::acos(11.0 / radius);
    let rolled = |t: f64| {
        let (s, c) = det::sin_cos(t);
        let q = radius * c - 11.0;
        let h = (offset_radius * offset_radius - q * q).sqrt();
        let l = 11.0 * (1.0 - 1.0 / offset_radius);
        let across = radius / offset_radius - 10.0;
        let j0 = 10.0 * ((l + across * c) * c + a * s * s);
        let j1 = a * (l * c + across);
        let depth = h - 1.0;
        let rise = h * (1.0 - 1.0 / offset_radius);
        let x = q / offset_radius;
        let primitive = x - (x * (1.0 - x * x).sqrt() + det::asin(x)) / 2.0;
        depth * j0 + (depth * j1 - rise * j0) / 2.0 - rise * j1 / 3.0 + primitive * radius * c
    };
    let panels = 8192;
    let step = limit / f64::from(panels);
    let mut sum = rolled(0.0) + rolled(limit);
    for i in 1..panels {
        let weight = if i % 2 == 0 { 2.0 } else { 4.0 };
        sum += weight * rolled(f64::from(i) * step);
    }
    2.0 * ((PI - limit) * flat + step * sum / 3.0)
}

/// Check the issue's chamfer without changing its definition. At y=0 its round foot is
/// `(11+(a-1)/(1+b),0,9-sqrt((1+b)^2-(a-1)^2)/(1+b))`, so its straight setback is
/// the norm from `(10,0,8)`, not its x projection. The symmetry station is the minimum:
/// as q grows from 0 to a-1 the squared radial gap decreases faster than the squared
/// height grows (the derivative has negative sign for these sizes).
fn assert_bore_rollover_noted(b: &Body, a: f64, down: f64, turn: bool) {
    use solidcore_ops::blend::take_narrow_rim_chamfer;

    let _ = take_narrow_rim_chamfer();
    let before = b.volume(1e-9).unwrap();
    let made = chamfer_bore(b, a, down, turn);
    let report = made.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{a}, {down}: {report}");
    let cut = before - made.volume(1e-9).unwrap();
    let expected = bore_rollover_removed_volume(a, down);
    assert!(
        (cut - expected).abs() < 1e-4,
        "{a}, {down}: cut {cut}, expected {expected}"
    );
    let [width, asked] = take_narrow_rim_chamfer().expect("a rolled chamfer must name its width");
    let h = ((1.0 + down) * (1.0 + down) - (a - 1.0) * (a - 1.0)).sqrt();
    let x = 1.0 + (a - 1.0) / (1.0 + down);
    let z = 1.0 - h / (1.0 + down);
    let least = (x * x + z * z).sqrt();
    assert!((asked - a).abs() < 1e-9, "{asked} against {a}");
    assert!((width - least).abs() < 1e-4, "{width} against {least}");
}

/// #41948: all four reported sizes keep their fixed-offset volume, derived in
/// [`bore_rollover_removed_volume`], but must now report the smaller straight setback.
/// A built rollover without the width measurement fails the warning assertion.
/// The bore's construction and the chamfer's call sequence match the app's.
#[test]
fn a_bore_chamfer_rolling_onto_a_concave_round_notes_its_width() {
    fixes();
    for (a, b) in [(1.2, 1.2), (1.5, 1.5), (2.0, 2.0), (2.0, 3.9)] {
        assert_bore_rollover_noted(&plate_with_a_rounded_rib_and_bore(), a, b, false);
    }
}

/// Reflection in x and a quarter turn about x preserve the volumes and widths derived in
/// [`bore_rollover_removed_volume`]. Both must build and report the reduced width.
#[test]
fn a_bore_rollover_notes_the_same_width_mirrored_and_turned() {
    fixes();
    for turn in [false, true] {
        let b = plate_with_a_rounded_rib_and_bore();
        let matrix = if turn {
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
        } else {
            [
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
        };
        b.transform(&matrix).unwrap();
        assert_bore_rollover_noted(&b, 2.0, 2.0, turn);
    }
}

/// A warning belongs to the rolled result only. Check the flat neighbors first, then require
/// the rollover's warning (which fails without the fix), then check the neighbors again.
/// Their top rails have radius at most 10.99<11, so they stay on the flat. Pappus gives a cut of
/// `pi*a*b*(10+a/3)` for top a, down b: the triangle's area is a*b/2 and its centroid
/// radius is 10+a/3. Swapping 0.5 and 0.75 checks the side order without any rollover.
/// In particular the 0.99 control has 0.01 mm of flat left at its closest approach to
/// the round, and its lower foot is at z=7.01, above the bore bottom at z=4.
/// Its cut is `10.124433*pi`, leaving `21640 - 420.124433*pi` cubic mm.
#[test]
fn a_bore_chamfer_within_the_flat_keeps_its_volume_and_has_no_rollover_warning() {
    use solidcore_ops::blend::take_narrow_rim_chamfer;

    fixes();
    let _ = take_narrow_rim_chamfer();
    for after_rollover in [false, true] {
        if after_rollover {
            assert_bore_rollover_noted(&plate_with_a_rounded_rib_and_bore(), 2.0, 2.0, false);
        }
        for (a, down) in [(0.5, 0.5), (0.5, 0.75), (0.75, 0.5), (0.99, 0.99)] {
            let b = plate_with_a_rounded_rib_and_bore();
            let made = chamfer_bore(&b, a, down, false);
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{report}");
            let expected = 21640.0 - 410.0 * PI - bore_rollover_removed_volume(a, down);
            let got = made.volume(1e-9).unwrap();
            assert!((got - expected).abs() < 1e-5, "{got} against {expected}");
            assert_eq!(take_narrow_rim_chamfer(), None);
        }
    }
}

/// The older full-length rollover caller keeps its closed-form volume
/// ([`chamfer_added_area`]) and also reports the reduced setback. With a=1, r1=2,
/// d=1.5, its upper foot is `(9/7, -2+4*sqrt(3)/3.5)` and its lower foot is
/// `(0,2*sqrt(3)-2)`. The upper foot is nearer than 1.5 to the original edge.
/// Without the fix that reduction is silent too.
#[test]
fn a_full_length_chamfer_rollover_notes_its_reduced_setback() {
    use solidcore_ops::blend::take_narrow_rim_chamfer;

    fixes();
    let b = step(3.0);
    let rim = edge_at(&b, [3.0, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    let _ = take_narrow_rim_chamfer();
    let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Chamfer, &[e], &[1.5], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let expected = 1650.0 - 40.0 * (1.0 - PI / 4.0) + LENGTH * chamfer_added_area(1.0, 2.0, 1.5);
    let got = b.volume(1e-9).unwrap();
    assert!((got - expected).abs() < 1e-6, "{got} against {expected}");
    let [width, asked] = take_narrow_rim_chamfer().expect("the full-length rollover's width");
    let x = 9.0_f64 / 7.0;
    let y = -2.0 + 4.0 * 3.0_f64.sqrt() / 3.5;
    assert!((width - (x * x + y * y).sqrt()).abs() < 1e-5, "{width}");
    assert!((asked - 1.5).abs() < 1e-9, "{asked}");
}

/// A 40 x 40 x 5 plate with a boss of radius 8 standing 10 on its middle, the boss's wall cut in
/// two by the plane z = `seam` just above its foot: a band from the plate up to the seam, and
/// the rest of the wall above it, one cylinder.
fn boss_with_a_seam(seam: f64) -> Body {
    let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 5.0]).unwrap();
    let boss = make_cylinder([0.0, 0.0, 5.0], 8.0, 10.0).unwrap();
    let b = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
    let (_, order) = b.to_record().unwrap();
    let wall = b.face_at(&order, [0.0, 8.0, 10.0], 1e-6).unwrap().unwrap();
    let tool = Tool {
        surface: RecordSurface::Plane {
            origin: [0.0, 0.0, seam],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-20.0, 20.0], [-20.0, 20.0]],
    };
    let (split, _) = split_faces(&b, &order, &[wall], &[tool]).unwrap().unwrap();
    split
}

/// #3465 (T-2485): the boss's foot chamfered or rounded wider than the band below the seam.
/// The contact line on the wall leaves the band across the seam, a smooth edge where the
/// same cylinder runs on, and carries on across it on the wall above, as it does on a wall
/// with no seam. It was refused at the band's height: the rail rolled onto the wall above was
/// bounded against the band over the whole wall's domain (the band keeps the uncut wall's
/// height), which put the band at no distance from it. Built valid, each with the volume of
/// the plate and boss plus the ring Pappus gives for its section: a chamfer `d` adds the
/// triangle `d^2 / 2` whose centroid lies `d / 3` out from the wall, a round `r` the spandrel
/// `r^2 (1 - pi / 4)` whose centroid lies `r (5 / 6 - pi / 4) / (1 - pi / 4)` out.
#[test]
fn a_blend_at_a_boss_s_foot_runs_on_across_a_seam_in_its_wall() {
    fixes();
    let (radius, seam) = (8.0, 6.0);
    let solid = 40.0 * 40.0 * 5.0 + PI * radius * radius * 10.0;
    for (what, size) in [
        ("chamfer", 0.9),
        ("chamfer", 2.0),
        ("chamfer", 3.0),
        ("round", 3.0),
    ] {
        let b = boss_with_a_seam(seam);
        let e = edge_at(&b, [-radius, 0.0, 5.0]);
        let (kind, area, out) = if what == "chamfer" {
            (Blend::Chamfer, 0.5 * size * size, size / 3.0)
        } else {
            let area = size * size * (1.0 - PI / 4.0);
            (
                Blend::Round,
                area,
                size * (5.0 / 6.0 - PI / 4.0) / (1.0 - PI / 4.0),
            )
        };
        blend(&b, kind, &[e], &[size], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{what} {size}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what} {size}: {report}");
        let v = b.volume(1e-9).unwrap();
        let expected = solid + 2.0 * PI * (radius + out) * area;
        assert!(
            (v - expected).abs() < 1e-6,
            "{what} {size}: {v}, expected {expected}"
        );
    }
}

/// The volume a round `r` adds at the foot of a post of radius 25, standing `h` above a shelf
/// between the planes y = -`w` and y = `w`, its top edge rounded `r1`: the ball's section (its
/// contact on the wall, or on the top edge's round once `r` is past the wall's flat height
/// `h - r1`) turned about the post's axis and cut off by the shelf's two sides. A point `p` from
/// the axis turns through `2 asin(w / p)` between them, so a height's area is
/// `p^2 asin(w / p) + w sqrt(p^2 - w^2)` from the wall out to the ball, summed over the height by
/// Simpson's rule in a variable that softens the arcs' upright ends.
fn round_at_a_posts_foot(h: f64, r1: f64, w: f64, r: f64) -> f64 {
    let radius = 25.0;
    let a = h - r1;
    let (centre, top) = if r <= a {
        (radius + r, r)
    } else {
        let out = (det::powi(r + r1, 2) - det::powi(r - a, 2)).sqrt();
        (radius - r1 + out, a + r1 * (r - a) / (r + r1))
    };
    let wall = |z: f64| {
        if z <= a {
            radius
        } else {
            radius - r1 + (r1 * r1 - (z - a) * (z - a)).max(0.0).sqrt()
        }
    };
    let ball = |z: f64| centre - (r * r - (z - r) * (z - r)).max(0.0).sqrt();
    let within = |p: f64| p * p * det::asin(w / p) + w * (p * p - w * w).sqrt();
    let n = 2000;
    let mut total = 0.0;
    for (low, high) in [(0.0, a.min(top)), (a.min(top), top)] {
        for i in 0..=n {
            let s = f64::from(i) / f64::from(n);
            let z = low + (high - low) * s * s * (3.0 - 2.0 * s);
            let weight = match i {
                _ if i == 0 || i == n => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            let area = within(ball(z)) - within(wall(z));
            total += weight * area * (high - low) * 6.0 * s * (1.0 - s) / (3.0 * f64::from(n));
        }
    }
    total
}

/// #17221: the foot of a round post with a rounded top edge, beside a shelf that ends in the open
/// on both sides. Past the wall's flat height the round rolls onto the top edge's round, as it
/// does against a straight wall, and at the shelf's sides it is closed off across both the wall
/// and that round: the edge between them is a circle, where the cap was only split at a straight
/// one. Every rolled size was refused there; the first case, on the wall alone, built. Built
/// valid, each with the volume of its ball's section.
#[test]
fn a_round_at_a_post_s_foot_beside_a_shelf_rolls_onto_the_post_s_rounded_top() {
    fixes();
    for (h, r1, w, r) in [
        (4.5, 2.0, 9.0, 2.0),
        (2.5, 2.0, 9.0, 0.6),
        (2.5, 2.0, 9.0, 2.0),
        (3.5, 2.0, 15.0, 2.0),
        (2.1, 2.0, 3.0, 2.0),
        (12.0, 10.0, 9.0, 5.0),
    ] {
        let at = format!("{h} high, top {r1}, shelf {w}, r {r}");
        let post = make_cylinder([0.0, 0.0, -20.0], 25.0, 20.0 + h).unwrap();
        let shelf = make_box([10.0, -w, -15.0], [40.0, 2.0 * w, 15.0]).unwrap();
        let b = boolean(shelf, post, BooleanOp::Union).unwrap().unwrap();
        let top = edge_at(&b, [-25.0, 0.0, h]);
        blend(&b, Blend::Round, &[top], &[r1], &[], Corners::Filled).unwrap();
        let before = b.volume(1e-9).unwrap();
        let foot = edge_at(&b, [25.0, 0.0, 0.0]);
        blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{at}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{at}: {report}");
        let added = b.volume(1e-9).unwrap() - before;
        let expected = round_at_a_posts_foot(h, r1, w, r);
        assert!(
            (added - expected).abs() < 1e-6,
            "{at}: {added}, expected {expected}"
        );
    }
}

/// The post and shelf of the test before, its top left sharp and its wall cut in two by the plane
/// z = 1, one cylinder, and the foot's ends off that cylinder by `off`, more than the body's
/// tolerance but within their own, as an imported body may have them. The round, larger than the
/// lower band, runs on across the bent seam between the bands, and its cap is split there as at
/// the edge of a rounded top. Unsplit, the trim leaks: every case but the last was refused.
/// Built valid, with the volume of the round at an uncut wall.
#[test]
fn a_round_at_a_post_s_foot_beside_a_shelf_runs_on_across_a_bent_seam_in_the_wall() {
    fixes();
    let (w, r) = (9.0, 2.0);
    for off in [0.0, 5e-6, 5e-5] {
        let post = make_cylinder([0.0, 0.0, -20.0], 25.0, 32.0).unwrap();
        let shelf = make_box([10.0, -w, -15.0], [40.0, 2.0 * w, 15.0]).unwrap();
        let b = boolean(shelf, post, BooleanOp::Union).unwrap().unwrap();
        let (_, order) = b.to_record().unwrap();
        let wall = b.face_at(&order, [0.0, 25.0, 6.0], 1e-6).unwrap().unwrap();
        let tool = Tool {
            surface: RecordSurface::Plane {
                origin: [0.0, 0.0, 1.0],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[-40.0, 40.0], [-40.0, 40.0]],
        };
        let (b, _) = split_faces(&b, &order, &[wall], &[tool]).unwrap().unwrap();
        let (mut record, _) = b.to_record().unwrap();
        let x = (25.0_f64 * 25.0 - w * w).sqrt();
        let mut moved = 0;
        for v in &mut record.vertices {
            let [px, py, pz] = v.point;
            if (px - x).abs() < 1e-6 && (py.abs() - w).abs() < 1e-6 && pz.abs() < 1e-6 {
                v.point[0] += off;
                v.tolerance = v.tolerance.max(2.0 * off);
                moved += 1;
            }
        }
        assert_eq!(moved, 2, "the foot's two ends");
        let (b, _) = Body::from_record(&record, false).unwrap();
        let before = b.volume(1e-9).unwrap();
        let foot = edge_at(&b, [25.0, 0.0, 0.0]);
        blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("off by {off}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "off by {off}: {report}");
        let added = b.volume(1e-9).unwrap() - before;
        let expected = round_at_a_posts_foot(12.0, 2.0, w, r);
        assert!(
            (added - expected).abs() < 1e-6,
            "off by {off}: {added}, expected {expected}"
        );
    }
}

/// The post and shelf of the rounded top with a slot cut through both, between the planes
/// y = -`s` and y = `s` (#17221, the reporter's part): each foot runs from the shelf's side to the
/// slot's wall, which does not stand across the foot there. The round ends flush on that wall, on
/// the wall's edge with the post's rounded top. Both feet are rounded, one after the other, each
/// with the volume of its half of the shelf less the slot's. Every rolled size was refused.
#[test]
fn a_round_at_a_post_s_foot_ends_on_a_slot_cut_through_the_post_s_rounded_top() {
    fixes();
    for (h, r1, w, s, r) in [
        (2.5, 2.0, 9.0, 1.0, 0.6),
        (2.5, 2.0, 9.0, 1.0, 2.0),
        (2.5, 2.0, 15.0, 4.0, 2.0),
        (12.0, 10.0, 9.0, 1.0, 5.0),
    ] {
        let at = format!("{h} high, top {r1}, shelf {w}, slot {s}, r {r}");
        let post = make_cylinder([0.0, 0.0, -20.0], 25.0, 20.0 + h).unwrap();
        let shelf = make_box([10.0, -w, -15.0], [40.0, 2.0 * w, 15.0]).unwrap();
        let b = boolean(shelf, post, BooleanOp::Union).unwrap().unwrap();
        let top = edge_at(&b, [-25.0, 0.0, h]);
        blend(&b, Blend::Round, &[top], &[r1], &[], Corners::Filled).unwrap();
        let slot = make_box([0.0, -s, -40.0], [60.0, 2.0 * s, 80.0]).unwrap();
        let b = boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap();
        let half = 0.5 * (round_at_a_posts_foot(h, r1, w, r) - round_at_a_posts_foot(h, r1, s, r));
        let mut before = b.volume(1e-9).unwrap();
        for side in [1.0, -1.0] {
            let angle = 0.5 * (det::asin(s / 25.0) + det::asin(w / 25.0));
            let middle = [25.0 * det::cos(angle), side * 25.0 * det::sin(angle), 0.0];
            let foot = edge_at(&b, middle);
            blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{at}, side {side}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{at}, side {side}: {report}");
            let after = b.volume(1e-9).unwrap();
            assert!(
                (after - before - half).abs() < 1e-6,
                "{at}, side {side}: {}, expected {half}",
                after - before
            );
            before = after;
        }
    }
}

/// A convex round on a block `w` deep along z: its top y = 0 runs from the back face x = 0 to
/// the front face x = w, whose rim (w, 0) is rounded `r1` first, so the top is flat for
/// `a = w - r1` and then runs on tangentially into the rim's round.
fn block(w: f64) -> Body {
    make_box([0.0, -10.0, 0.0], [w, 10.0, LENGTH]).unwrap()
}

/// The section area a convex round `r` on the back edge (0, 0) removes, the top flat for `a`
/// and then the rim's round of radius `r1` (centre (a, -r1)): the quarter-square spandrel while
/// the ball stays on the flat; past it, the region bounded by the back face, the flat, the rim's
/// round up to the ball's contact and the ball, which touches the rim's round from inside (its
/// centre (r, c), (r - a)^2 + (c + r1)^2 = (r1 - r)^2), by Green's theorem over its arcs.
fn removed_area(a: f64, r1: f64, r: f64) -> f64 {
    if r <= a {
        return r * r * (1.0 - PI / 4.0);
    }
    let c = (det::powi(r1 - r, 2) - det::powi(r - a, 2)).sqrt() - r1;
    // the contact, at angle t about both centres (an inside tangency)
    let t = det::atan2(c + r1, r - a);
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    // back face and flat give nothing (x = 0, y = 0); the rim's round from pi/2 down to t, then
    // the ball from t up over its top to pi
    (arc(a, -r1, r1, PI / 2.0, t) + arc(r, c, r, t, PI)).abs()
}

/// The convex cases: block depth, rim radius, back-edge radius (flat `w - r1` below `r`, and the
/// ball inside the rim's round: `r <= (r1 + w - r1) / 2`).
const CONVEX_ROLLOVERS: &[(f64, f64, f64)] = &[
    (3.0, 2.0, 1.1),
    (3.0, 2.0, 1.3),
    (3.0, 2.0, 1.4),
    (4.0, 3.0, 1.5),
    (4.0, 3.0, 1.8),
];

#[test]
fn the_removed_area_oracle_agrees_with_a_polygon() {
    for &(w, r1, r) in CONVEX_ROLLOVERS {
        let a = w - r1;
        let c = (det::powi(r1 - r, 2) - det::powi(r - a, 2)).sqrt() - r1;
        let t = det::atan2(c + r1, r - a);
        let mut pts = vec![(0.0, 0.0), (a, 0.0)];
        let n = 20000;
        for i in 1..n {
            let u = PI / 2.0 + (t - PI / 2.0) * f64::from(i) / f64::from(n);
            pts.push((a + r1 * det::cos(u), -r1 + r1 * det::sin(u)));
        }
        for i in 0..=n {
            let u = t + (PI - t) * f64::from(i) / f64::from(n);
            pts.push((r + r * det::cos(u), c + r * det::sin(u)));
        }
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        let polygon = twice.abs() / 2.0;
        let closed = removed_area(a, r1, r);
        assert!(
            (polygon - closed).abs() < 1e-6,
            "{w} {r1} {r}: {polygon} vs {closed}"
        );
    }
}

/// The convex round's ball rolls off the top's flat onto the rim's round along the whole edge:
/// built and valid at the full check. Its faces are the closed form: the round is the ball's
/// cylinder from the contact over its top to the back face (area and centroid), the rim's round
/// keeps its band below the contact, and the back face ends at the ball's centre height. The
/// volume is the closed form within the end faces' trims: the integrator reads them, and they lie
/// within the body's tolerance of their edges (the edges themselves are exact), so it is graded
/// to that tolerance times the length and the end face's perimeter. The control within the flat
/// builds as today.
#[test]
fn full_length_convex_rollover_builds() {
    fixes();
    let tol = 1e-5;
    for &(w, r1, r) in CONVEX_ROLLOVERS {
        let a = w - r1;
        let b = block(w);
        let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
        let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("w {w} r1 {r1} r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "w {w} r1 {r1} r {r}: {report}");
        let c = (det::powi(r1 - r, 2) - det::powi(r - a, 2)).sqrt() - r1;
        let t = det::atan2(c + r1, r - a);
        let order = b.to_record().unwrap().1;
        let faces: Vec<_> = (0..order.faces.len())
            .map(|i| {
                let fc = b.face_centroid(&order, i, 1e-10).unwrap();
                (fc, b.face_plane_normal(&order, i).unwrap())
            })
            .collect();
        let curved: Vec<_> = faces
            .iter()
            .filter(|f| f.1.is_none())
            .map(|f| &f.0)
            .collect();
        assert_eq!(
            curved.len(),
            2,
            "w {w} r1 {r1} r {r}: the rim's round and the new round"
        );
        let (round, rim) = if curved[0].centroid[0] < curved[1].centroid[0] {
            (curved[0], curved[1])
        } else {
            (curved[1], curved[0])
        };
        let close = |x: f64, y: f64, what: &str| {
            assert!(
                (x - y).abs() < 1e-9,
                "w {w} r1 {r1} r {r}: {what} {x}, expected {y}"
            );
        };
        close(round.area, r * (PI - t) * LENGTH, "round's area");
        close(
            round.centroid[0],
            r - r * det::sin(t) / (PI - t),
            "round's centroid x",
        );
        close(
            round.centroid[1],
            c + r * (det::cos(t) + 1.0) / (PI - t),
            "round's centroid y",
        );
        close(rim.area, r1 * t * LENGTH, "rim round's area");
        let back = faces
            .iter()
            .find(|f| f.1.is_some_and(|n| n.value[0] < -0.5))
            .unwrap();
        close(back.0.area, (10.0 + c) * LENGTH, "back face's area");
        let v = b.volume(1e-9).unwrap();
        let e = w * 10.0 * LENGTH
            - LENGTH * r1 * r1 * (1.0 - PI / 4.0)
            - LENGTH * removed_area(a, r1, r);
        let perimeter = w + (10.0 - r1) + r1 * t + r * (PI - t) + (10.0 + c);
        assert!(
            (v - e).abs() < tol * LENGTH * perimeter,
            "w {w} r1 {r1} r {r}: {v}, expected {e}"
        );
    }
    let (w, r1, r) = (3.0, 2.0, 0.8);
    let b = block(w);
    let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
    let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-9).unwrap();
    let e = w * 10.0 * LENGTH
        - LENGTH * r1 * r1 * (1.0 - PI / 4.0)
        - LENGTH * removed_area(w - r1, r1, r);
    assert!((v - e).abs() < 1e-6, "control: {v}, expected {e}");
}

/// The tab of SolidCraft #34471, its section in the xy plane and swept `LENGTH` along z: a
/// slot-ended tab (the circle of radius 10 about O = (60, 10) from (70, 10) round over its top to
/// B at 150 degrees, the line on from B to C = (36.904746, -10.00142), which runs into the circle
/// tangentially at B, the bottom y = -10 and the side x = 70) split by the mitre plane through
/// P0 = (51.657752, 15.514244) of normal (0.76903, 0.63922), the side below the plane kept. The
/// mitre leaves a 3.46 degree strip of the circle between P0 and B.
struct MitreStrip {
    /// The mitre's unit normal (out of the kept side) and its height `n . p` on the mitre.
    n: (f64, f64),
    k: f64,
    /// P0's angle about O.
    a0: f64,
    /// B, C, the bottom corner D and the mitre's foot E on the side x = 70.
    b: (f64, f64),
    c: (f64, f64),
    d: (f64, f64),
    e: (f64, f64),
}

const STRIP_O: (f64, f64) = (60.0, 10.0);
const STRIP_R: f64 = 10.0;

fn mitre_strip() -> MitreStrip {
    let l = (0.76903f64 * 0.76903 + 0.63922 * 0.63922).sqrt();
    let n = (0.76903 / l, 0.63922 / l);
    let p0 = (51.657752, 15.514244);
    let k = n.0 * p0.0 + n.1 * p0.1;
    let a0 = det::atan2(p0.1 - STRIP_O.1, p0.0 - STRIP_O.0);
    let b = (
        STRIP_O.0 + STRIP_R * det::cos(PI * 5.0 / 6.0),
        STRIP_O.1 + STRIP_R * det::sin(PI * 5.0 / 6.0),
    );
    MitreStrip {
        n,
        k,
        a0,
        b,
        c: (36.904746, -10.00142),
        d: (70.0, -10.0),
        e: (70.0, (k - n.0 * 70.0) / n.1),
    }
}

/// The tab's kept piece, swept from its section.
fn mitre_strip_body(s: &MitreStrip) -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::{create_arc, create_line_segment};
    use solidcore::sweep::api_brep::create_linear_sweep;
    common::built(|k| {
        let p = |q: (f64, f64)| Point3::new(q.0, q.1, 0.0);
        let on = |a: f64| {
            (
                STRIP_O.0 + STRIP_R * det::cos(a),
                STRIP_O.1 + STRIP_R * det::sin(a),
            )
        };
        let curves = [
            KCurve::from(create_line_segment(p(s.e), p(on(s.a0)))?),
            KCurve::from(create_arc(p(STRIP_O), STRIP_R, s.a0.to_degrees(), 150.0)?),
            KCurve::from(create_line_segment(p(s.b), p(s.c))?),
            KCurve::from(create_line_segment(p(s.c), p(s.d))?),
            KCurve::from(create_line_segment(p(s.d), p(s.e))?),
        ];
        let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
        create_linear_sweep(k, &refs, solidcore::Vec3::new(0.0, 0.0, 1.0), LENGTH, true)
    })
}

/// `1/2 ∮ x dy - y dx` along the segment from `p` to `q`.
fn segment_area(p: (f64, f64), q: (f64, f64)) -> f64 {
    0.5 * (p.0 * q.1 - q.0 * p.1)
}

/// `1/2 ∮ x dy - y dx` along the strip's circle from angle `from` to `to`.
fn strip_arc_area(from: f64, to: f64) -> f64 {
    let (cx, cy, r) = (STRIP_O.0, STRIP_O.1, STRIP_R);
    0.5 * (r * r * (to - from) + cx * r * (det::sin(to) - det::sin(from))
        - cy * r * (det::cos(to) - det::cos(from)))
}

/// The kept piece's section area, by Green's theorem round E, P0, the strip, B, C, D.
fn mitre_strip_area(s: &MitreStrip) -> f64 {
    let p0 = (
        STRIP_O.0 + STRIP_R * det::cos(s.a0),
        STRIP_O.1 + STRIP_R * det::sin(s.a0),
    );
    (segment_area(s.e, p0)
        + strip_arc_area(s.a0, PI * 5.0 / 6.0)
        + segment_area(s.b, s.c)
        + segment_area(s.c, s.d)
        + segment_area(s.d, s.e))
    .abs()
}

/// The section area the convex round `r` on the edge between the mitre and the strip removes:
/// its ball touches the mitre and the plane through B and C (the strip is too narrow for it to
/// touch the strip: its contact on that plane lies past B), its centre `c` where the two planes'
/// offsets by `r` into the material meet, and its contacts T1 = c + r n on the mitre and
/// T2 = c - r m on the plane (m that plane's normal into the material). The region from the
/// centre to T2, back along the plane to B, round the strip to P0, along the mitre to T1 and back
/// to the centre, by Green's theorem, less the ball's sector between T1 and T2. Also T2's
/// distance past B along the plane.
fn mitre_strip_removed_area(s: &MitreStrip, r: f64) -> (f64, f64) {
    let along = (s.c.0 - s.b.0, s.c.1 - s.b.1);
    let l = (along.0 * along.0 + along.1 * along.1).sqrt();
    let along = (along.0 / l, along.1 / l);
    // the plane's normal into the material: towards the axis O
    let mut m = (-along.1, along.0);
    if m.0 * (STRIP_O.0 - s.b.0) + m.1 * (STRIP_O.1 - s.b.1) < 0.0 {
        m = (-m.0, -m.1);
    }
    // n . c = k - r, m . (c - B) = r
    let (a11, a12, b1) = (s.n.0, s.n.1, s.k - r);
    let (a21, a22, b2) = (m.0, m.1, r + m.0 * s.b.0 + m.1 * s.b.1);
    let det = a11 * a22 - a12 * a21;
    let c = ((b1 * a22 - a12 * b2) / det, (a11 * b2 - b1 * a21) / det);
    let t1 = (c.0 + r * s.n.0, c.1 + r * s.n.1);
    let t2 = (c.0 - r * m.0, c.1 - r * m.1);
    let past = (t2.0 - s.b.0) * along.0 + (t2.1 - s.b.1) * along.1;
    let p0 = (
        STRIP_O.0 + STRIP_R * det::cos(s.a0),
        STRIP_O.1 + STRIP_R * det::sin(s.a0),
    );
    let region = (segment_area(c, t2)
        + segment_area(t2, s.b)
        + strip_arc_area(PI * 5.0 / 6.0, s.a0)
        + segment_area(p0, t1)
        + segment_area(t1, c))
    .abs();
    let u = (t1.0 - c.0, t1.1 - c.1);
    let v = (t2.0 - c.0, t2.1 - c.1);
    let angle = det::atan2((u.0 * v.1 - u.1 * v.0).abs(), u.0 * v.0 + u.1 * v.1);
    (region - 0.5 * r * r * angle, past)
}

/// The radii of the mitre strip's round: those to 3.5 built before #34471's fix; from about
/// 3.554 the strip's offset no longer meets the mitre's (the axis lies 2.891 from the mitre on
/// the cut-away side, so they meet only while 2.891 + r <= 10 - r), and 4 and 5 failed.
const MITRE_STRIP_RADII: &[f64] = &[0.5, 1.0, 2.0, 3.0, 3.5, 4.0, 5.0];

#[test]
fn the_mitre_strip_oracle_agrees_with_a_polygon() {
    let s = mitre_strip();
    let n = 20000;
    let arc = |from: f64, to: f64| -> Vec<(f64, f64)> {
        (0..=n)
            .map(|i| {
                let a = from + (to - from) * f64::from(i) / f64::from(n);
                (
                    STRIP_O.0 + STRIP_R * det::cos(a),
                    STRIP_O.1 + STRIP_R * det::sin(a),
                )
            })
            .collect()
    };
    let polygon = |pts: &[(f64, f64)]| {
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        twice.abs() / 2.0
    };
    let mut kept = arc(s.a0, PI * 5.0 / 6.0);
    kept.extend([s.c, s.d, s.e]);
    let a0 = mitre_strip_area(&s);
    assert!(
        (polygon(&kept) - a0).abs() < 1e-6,
        "{} vs {a0}",
        polygon(&kept)
    );
    // the issue's derivation (its comment): the kept piece before the round, and after R4 and R5
    assert!((a0 * LENGTH - 4540.929).abs() < 1e-3, "{}", a0 * LENGTH);
    for &(r, volume) in &[(4.0, 4465.291), (5.0, 4422.723)] {
        let (removed, past) = mitre_strip_removed_area(&s, r);
        assert!(past > 0.0, "r {r}: the contact lies past B");
        let got = (a0 - removed) * LENGTH;
        assert!(
            (got - volume).abs() < 1e-3,
            "r {r}: {got}, expected {volume}"
        );
    }
}

/// SolidCraft #34471: an R4 or R5 round on the edge between the mitre and the strip. Its ball
/// touches the mitre and the plane beyond the strip's far edge B at every radius, and the strip
/// is consumed. From about r 3.554 the strip's offset (the circle of radius 10 - r) no longer
/// meets the mitre's, so `cylinder_rollover_supports` proposed no roll-over, the round between
/// the mitre and the strip has no solution, and the blend failed (status 1001). Built and valid
/// at the full check at every radius, the strip gone (the round in its place, as many faces as
/// before), the volume the closed form graded as `full_length_convex_rollover_builds` grades it.
#[test]
fn a_convex_round_past_a_strip_too_narrow_for_its_ball_rolls_onto_the_plane_beyond() {
    fixes();
    let s = mitre_strip();
    let a0 = mitre_strip_area(&s);
    let p0 = (
        STRIP_O.0 + STRIP_R * det::cos(s.a0),
        STRIP_O.1 + STRIP_R * det::sin(s.a0),
    );
    for &r in MITRE_STRIP_RADII {
        let b = mitre_strip_body(&s);
        let faces = b.to_record().unwrap().1.faces.len();
        let e = edge_at(&b, [p0.0, p0.1, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        assert_eq!(
            b.to_record().unwrap().1.faces.len(),
            faces,
            "r {r}: the round in the strip's place"
        );
        let (removed, past) = mitre_strip_removed_area(&s, r);
        assert!(past > 0.0, "r {r}: the contact lies past B");
        let v = b.volume(1e-9).unwrap();
        let expected = (a0 - removed) * LENGTH;
        // the body's tolerance times the length and the end face's perimeter, under 100 at every
        // radius (the side 3.4, the bottom 33.1, the slope 28.9, the mitre 28.7, the strip 0.6;
        // the round is shorter than the corner it replaces)
        let tol = 1e-5 * LENGTH * 100.0;
        assert!(
            (v - expected).abs() < tol,
            "r {r}: {v}, expected {expected}"
        );
    }
}

/// A convex round larger than the convex round beyond the top's flat cannot roll onto it: its
/// ball, inside the material, would have to fit inside that round, and it does not (that round's
/// offset by the ball folds). The rollover declines it, and it is refused as without the
/// rollover: too large, fitting the flat the rim's round leaves (less the fit margin).
#[test]
fn a_convex_round_larger_than_the_round_beyond_is_not_rolled_over() {
    fixes();
    for &(w, r1, r) in &[(3.0, 1.0, 2.5), (3.0, 2.0, 2.4)] {
        let b = block(w);
        let e = edge_at(&b, [w, 0.0, LENGTH / 2.0]);
        blend(&b, Blend::Round, &[e], &[r1], &[], Corners::Filled).unwrap();
        let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
        let flat = w - r1;
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge { size, .. }) => assert!(
                size < flat && size > flat - 0.02,
                "w {w} r1 {r1} r {r}: fit {size}, the flat {flat}"
            ),
            other => panic!("w {w} r1 {r1} r {r}: {other:?}"),
        }
    }
}

/// The rim of a recess with `sides` equal sides, 6 from its middle, in a plate whose top runs
/// through a concave round of 3 up into a wall (solidcraft#42295). The side at x = 0 faces the
/// round, its foot `gap` away.
mod recess_rim_beside_a_round {
    use super::*;
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    const ROUND: f64 = 3.0;
    const INNER: f64 = 6.0;

    /// The direction of side `i`, from the recess's middle.
    fn side(sides: usize, i: usize) -> [f64; 2] {
        let a = 2.0 * PI * i as f64 / sides as f64;
        [det::cos(a), det::sin(a)]
    }

    /// The middle of the rim's edge on side `i`.
    fn middle(sides: usize, i: usize) -> [f64; 3] {
        let [c, s] = side(sides, i);
        [INNER * c - INNER, INNER * s, 0.0]
    }

    fn plate(sides: usize, gap: f64) -> Body {
        let outer = INNER / det::cos(PI / sides as f64);
        let corners: Vec<[f64; 2]> = (0..sides)
            .map(|i| {
                let a = (2 * i + 1) as f64 * PI / sides as f64;
                [outer * det::cos(a) - INNER, outer * det::sin(a)]
            })
            .collect();
        plate_with(gap, &corners)
    }

    /// The plate with the recess of the outline `corners`, the round's foot at `x = gap`.
    fn plate_with(gap: f64, corners: &[[f64; 2]]) -> Body {
        let foot = gap + ROUND;
        let floor = make_box([-20.0, -16.0, -10.0], [20.0 + foot, 32.0, 10.0]).unwrap();
        let wall = make_box([foot, -16.0, -10.0], [8.0, 32.0, 30.0]).unwrap();
        let b = boolean(floor, wall, BooleanOp::Union).unwrap().unwrap();
        let foot = edge_at(&b, [foot, 0.0, 0.0]);
        blend(&b, Blend::Round, &[foot], &[ROUND], &[], Corners::Filled).unwrap();
        let point = |i: usize| {
            let [x, y] = corners[i % corners.len()];
            Vec2::new(x, y)
        };
        let segs = (0..corners.len())
            .map(|i| Seg2::Line {
                a: point(i),
                b: point(i + 1),
            })
            .collect();
        let outline = Region2 {
            outer: Loop2 { segs },
            holes: vec![],
        };
        let tool = extrude_planar_regions(&Plane::XY, &[outline], -5.0, 5.0).unwrap();
        boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap()
    }

    /// The plate's top at `x`, and how high a ball of radius `r` under it has its centre there.
    fn heights(gap: f64, r: f64, x: f64) -> (f64, f64) {
        let past = (x - gap).max(0.0);
        let under = |d: f64| ROUND - (d * d - past * past).sqrt();
        (under(ROUND), under(ROUND + r))
    }

    /// The highest point over `(x, y)` that a ball reaches rolling in the material along side
    /// `i`; `None` over the recess's side of it. A place `d` from the side is reached from
    /// further in where the ball that touches the top there is clear of the side. Else the ball
    /// touches the side: its centre is `r` from it, and somewhere along it the ball is highest.
    fn reached(sides: usize, i: usize, gap: f64, r: f64, [x, y]: [f64; 2]) -> Option<f64> {
        let [c, s] = side(sides, i);
        let d = (x + INNER) * c + y * s - INNER;
        let along = y * c - (x + INNER) * s;
        if d <= 0.0 {
            return None;
        }
        let (top, _) = heights(gap, r, x);
        if d + r * (x - gap).max(0.0) / ROUND * c >= r {
            return Some(top);
        }
        let half = (r * r - (r - d) * (r - d)).sqrt();
        let ball = |t: f64| {
            let (_, centre) = heights(gap, r, (INNER + r) * c - t * s - INNER);
            centre + (half * half - (along - t) * (along - t)).max(0.0).sqrt()
        };
        let (mut low, mut high) = (along - half, along + half);
        for _ in 0..50 {
            let third = (high - low) / 3.0;
            if ball(low + third) < ball(high - third) {
                low += third;
            } else {
                high -= third;
            }
        }
        Some(ball(0.5 * (low + high)).min(top))
    }

    /// What rounds of `r` on the sides `picked` take: the height between the top and the highest
    /// ball, over the ground beside each side out to the bisectors of the corners. A side not
    /// picked keeps the top whole. With the distance `r t^2` the integrand is smooth at the side,
    /// where the ball's height has a square root.
    fn taken(sides: usize, picked: &[usize], gap: f64, r: f64) -> f64 {
        const N: usize = 240;
        let widen = det::tan(PI / sides as f64);
        let mut sum = 0.0;
        for i in 0..sides {
            let [c, s] = side(sides, i);
            for j in 0..N {
                let t = (j as f64 + 0.5) / N as f64;
                let d = r * t * t;
                let width = 2.0 * (INNER + d) * widen;
                for k in 0..N {
                    let v = width * ((k as f64 + 0.5) / N as f64 - 0.5);
                    let at = [(INNER + d) * c - v * s - INNER, (INNER + d) * s + v * c];
                    let (top, _) = heights(gap, r, at[0]);
                    let left = [i, (i + 1) % sides, (i + sides - 1) % sides]
                        .into_iter()
                        .filter_map(|n| {
                            let kept = reached(sides, n, gap, r, at)?;
                            Some(if picked.contains(&n) { kept } else { top })
                        })
                        .fold(f64::NEG_INFINITY, f64::max);
                    sum += (top - left) * 2.0 * r * t / N as f64 * width / N as f64;
                }
            }
        }
        sum
    }

    fn assert_rounded(sides: usize, picked: &[usize], gap: f64, r: f64) {
        let what = format!("{sides} sides, {picked:?} picked, gap {gap}, r {r}");
        let b = plate(sides, gap);
        let before = b.volume(1e-9).unwrap();
        let edges: Vec<usize> = picked
            .iter()
            .map(|&i| edge_at(&b, middle(sides, i)))
            .collect();
        let made = blend(
            &b,
            Blend::Round,
            &edges,
            &vec![r; edges.len()],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        assert_eq!(b.solid_count().unwrap(), 1, "{what}");
        assert!(made.made.len() >= picked.len(), "{what}: {:?}", made.made);
        let (got, want) = (
            before - b.volume(1e-9).unwrap(),
            taken(sides, picked, gap, r),
        );
        assert!(
            (got - want).abs() < 2e-4 * want,
            "{what}: took {got}, the ball leaves {want}"
        );
    }

    /// The strip is wide enough: the rounds stay on the flat top and meet in the kernel's own
    /// corners. Holds the integral of [`taken`] to a build that does not use the sides.
    #[test]
    fn a_rim_whose_rounds_stay_on_the_flat_takes_what_the_ball_leaves() {
        fixes();
        assert_rounded(4, &[0, 1, 2, 3], 1.0, 0.8);
        assert_rounded(6, &[0, 1, 2, 3, 4, 5], 1.0, 0.8);
    }

    /// The strip is narrower than the round, which was refused: "no corner where its rounds meet
    /// could be built at this size", or as a contact line leaving its face.
    #[test]
    fn a_rim_whose_round_rolls_over_the_strip_onto_the_round_builds() {
        fixes();
        for (gap, r) in [(0.2, 0.22), (0.2, 0.8), (0.05, 0.8), (0.2, 2.0)] {
            assert_rounded(4, &[0, 1, 2, 3], gap, r);
            assert_rounded(6, &[0, 1, 2, 3, 4, 5], gap, r);
        }
    }

    /// Part of the rim: a side not picked stays sharp, and the round beside it ends on its wall.
    #[test]
    fn two_neighbouring_edges_of_the_rim_build() {
        fixes();
        assert_rounded(4, &[0, 1], 0.2, 0.8);
        assert_rounded(6, &[5, 0], 0.2, 0.8);
    }

    /// The rim of `b`'s square recess is refused at 0.8, and `b` is as it was.
    fn assert_left_alone(b: &Body) {
        let before = b.volume(1e-9).unwrap();
        let edges: Vec<usize> = (0..4).map(|i| edge_at(b, middle(4, i))).collect();
        blend(b, Blend::Round, &edges, &[0.8; 4], &[], Corners::Filled).unwrap_err();
        assert_eq!(b.volume(1e-9).unwrap().to_bits(), before.to_bits());
    }

    /// A square recess 0.2 from the plate's outer side, a sharp edge. The rounds beside that side
    /// end where the plate does, not on another round, and the one along it would pass its edge:
    /// these are not sides that make up the part, so the refusal stands and the part is left alone.
    #[test]
    fn a_rim_beside_the_plates_sharp_edge_is_left_alone() {
        fixes();
        let floor = make_box([-20.0, -16.0, -10.0], [20.2, 32.0, 10.0]).unwrap();
        let recess = make_box([-12.0, -6.0, -5.0], [12.0, 12.0, 10.0]).unwrap();
        let b = boolean(floor, recess, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        assert_left_alone(&b);
    }

    /// The recess turned a little against the round, so the strip narrows along its side. That
    /// side's round is built under the concave round and not onto it (main refuses it in the
    /// recess), 3.6 % too much taken over the whole rim at a turn of 0.02. It is no answer:
    /// either the rim takes what the ball leaves, or it is refused.
    #[test]
    fn a_rim_turned_against_the_round_is_never_cut_into_the_round() {
        fixes();
        for turn in [0.005, 0.02, 0.05] {
            let (s, c) = (det::sin(turn), det::cos(turn));
            let at = |[x, y]: [f64; 2]| [x * c - y * s - INNER, x * s + y * c, 0.0];
            let corners = [[6.0, 6.0], [-6.0, 6.0], [-6.0, -6.0], [6.0, -6.0]].map(at);
            let nearest = corners.iter().fold(f64::NEG_INFINITY, |a, p| a.max(p[0]));
            let b = plate_with(0.2 + nearest, &corners.map(|[x, y, _]| [x, y]));
            let before = b.volume(1e-9).unwrap();
            let edges: Vec<usize> = [[6.0, 0.0], [0.0, 6.0], [-6.0, 0.0], [0.0, -6.0]]
                .map(|p| edge_at(&b, at(p)))
                .to_vec();
            let made = blend(&b, Blend::Round, &edges, &[0.8; 4], &[], Corners::Filled);
            if made.is_ok() {
                // on a wide strip the four rounds take 6.7889, and each side at most its part
                // less than that: the turned side takes less than on a wide strip, as it runs
                // onto the round for more than half its length
                let took = before - b.volume(1e-9).unwrap();
                assert!(took < 6.7, "turn {turn}: took {took}");
            }
        }
    }

    /// A post stands in the recess and rises through the rounds' height beside the rim. It is no
    /// part of the sides, so the rounds are refused as before and the part is left alone.
    #[test]
    fn a_rim_with_a_post_in_its_recess_is_left_alone() {
        fixes();
        let b = plate(4, 0.2);
        let post = make_box([-7.0, -1.0, -6.0], [2.0, 2.0, 8.0]).unwrap();
        let b = boolean(b, post, BooleanOp::Union).unwrap().unwrap();
        assert_left_alone(&b);
    }
}

/// A concave round between a plane and a boss, past a face that runs on tangentially into the
/// boss (#15767, the round of SolidCraft #15641's test9 between its arm and its R18 boss). The
/// section, in the xy plane and swept 5 along z: a rectangle x -72..0, y -65..-40, joined below
/// by x -72..-36 down to y -90 and the bottom half of the circle of radius 18 about
/// B = (-54, -90). The side x = -36 is 25 long and runs into the circle tangentially at
/// (-36, -90). The corner C = (-36, -65), between the side and the face y = -65, is rounded
/// r > 25: the ball touches y = -65 and the boss, so its centre is at y = -65 - r and 18 + r from
/// B, x = -54 + sqrt((18 + r)^2 - (r - 25)^2) (for r = 28, -54 + sqrt(46^2 - 3^2)). Its contact
/// on the boss lies past the side's end, and the side is consumed: its whole rail rolls over the
/// tangent edge.
fn arm_and_boss() -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::{create_arc, create_line_segment};
    use solidcore::sweep::api_brep::create_linear_sweep;
    common::built(|k| {
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let curves = [
            KCurve::from(create_line_segment(p(0.0, -65.0), p(0.0, -40.0))?),
            KCurve::from(create_line_segment(p(0.0, -40.0), p(-72.0, -40.0))?),
            KCurve::from(create_line_segment(p(-72.0, -40.0), p(-72.0, -90.0))?),
            KCurve::from(create_arc(p(-54.0, -90.0), 18.0, 180.0, 360.0)?),
            KCurve::from(create_line_segment(p(-36.0, -90.0), p(-36.0, -65.0))?),
            KCurve::from(create_line_segment(p(-36.0, -65.0), p(0.0, -65.0))?),
        ];
        let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
        create_linear_sweep(k, &refs, solidcore::Vec3::new(0.0, 0.0, 1.0), 5.0, true)
    })
}

/// The section area the round `r` adds at C: bounded by the face y = -65 from C to the ball's
/// contact T1, the ball's arc to its contact T2 on the boss, the boss's arc from T2 to (-36, -90)
/// and the side back to C, by Green's theorem (`1/2 ∮ x dy - y dx`).
fn boss_round_area(r: f64) -> f64 {
    let (bx, by, rb) = (-54.0, -90.0, 18.0);
    let cy = -65.0 - r;
    let cx = bx + (det::powi(rb + r, 2) - det::powi(cy - by, 2)).sqrt();
    let line = |a: (f64, f64), b: (f64, f64)| 0.5 * (a.0 * b.1 - b.0 * a.1);
    let arc = |ox: f64, oy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + ox * rad * (det::sin(to) - det::sin(from))
            - oy * rad * (det::cos(to) - det::cos(from)))
    };
    // T1 straight above the ball's centre, T2 towards B: the ball's arc from T1 (angle pi/2) on
    // to T2, then the boss's arc from T2 (seen from B, the opposite direction) to angle 0 at
    // (-36, -90)
    let toward_b = det::atan2(by - cy, bx - cx);
    let from_b = toward_b - PI;
    let total = line((-36.0, -65.0), (cx, -65.0))
        + arc(cx, cy, r, PI / 2.0, toward_b)
        + arc(bx, by, rb, from_b, 0.0)
        + line((-36.0, -90.0), (-36.0, -65.0));
    total.abs()
}

#[test]
fn the_boss_round_area_oracle_agrees_with_a_polygon() {
    for r in [26.0_f64, 28.0, 30.0] {
        let cy = -65.0 - r;
        let cx = -54.0 + (det::powi(18.0 + r, 2) - det::powi(cy + 90.0, 2)).sqrt();
        let toward_b = det::atan2(-90.0 - cy, -54.0 - cx);
        let from_b = toward_b - PI;
        let n = 20000;
        let mut pts = vec![(-36.0, -65.0)];
        for i in 0..=n {
            let t = PI / 2.0 + (toward_b - PI / 2.0) * f64::from(i) / f64::from(n);
            pts.push((cx + r * det::cos(t), cy + r * det::sin(t)));
        }
        for i in 1..=n {
            let t = from_b - from_b * f64::from(i) / f64::from(n);
            pts.push((-54.0 + 18.0 * det::cos(t), -90.0 + 18.0 * det::sin(t)));
        }
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        let polygon = twice.abs() / 2.0;
        let closed = boss_round_area(r);
        assert!(
            (polygon - closed).abs() < 1e-5,
            "{r}: {polygon} vs {closed}"
        );
    }
}

/// The round `r` at C on the arm and boss: built, valid at the full check, its rails the straight
/// lines along z through the ball's contacts on y = -65 and on the boss (the latter past the
/// side's end), and its volume the closed form.
fn assert_boss_round_builds(r: f64) {
    use solidcore::query::api_queries::edge_closest_point;
    let height = 5.0;
    let profile = 72.0 * 25.0 + 36.0 * 25.0 + PI * 18.0 * 18.0 / 2.0;
    let b = arm_and_boss();
    let e = edge_at(&b, [-36.0, -65.0, height / 2.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r {r}: {report}");
    // the rails: straight lines along z through the ball's contacts
    let cy = -65.0 - r;
    let cx = -54.0 + (det::powi(18.0 + r, 2) - det::powi(cy + 90.0, 2)).sqrt();
    let d = (det::powi(cx + 54.0, 2) + det::powi(cy + 90.0, 2)).sqrt();
    let t2 = (
        -54.0 + 18.0 * (cx + 54.0) / d,
        -90.0 + 18.0 * (cy + 90.0) / d,
    );
    assert!(
        t2.1 < -90.0,
        "r {r}: the contact on the boss lies past the side's end"
    );
    let (k, brep) = common::kernel_copy(&b);
    for (x, y) in [(cx, -65.0), t2] {
        for z in [0.5, 2.5, 4.5] {
            let q = solidcore::Vec3::new(x, y, z);
            let on_edge = brep.edge_list().iter().any(|&e| {
                edge_closest_point(&k, &brep, e, q)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-7
            });
            assert!(on_edge, "r {r}: no rail through ({x}, {y}, {z})");
        }
    }
    let v = b.volume(1e-9).unwrap();
    let expected = height * (profile + boss_round_area(r));
    assert!(
        (v - expected).abs() < 1e-6,
        "r {r}: {v}, expected {expected}"
    );
}

#[test]
fn a_round_past_a_side_running_into_a_boss_rolls_onto_the_boss() {
    fixes();
    let height = 5.0;
    for r in [26.0, 28.0, 30.0] {
        assert_boss_round_builds(r);
    }
    // Past r = 3217 / 86 (37.41) the ball's contact on y = -65 lies past that face's end at
    // x = 0 ((18 + r)^2 - (r - 25)^2 = 86 r - 301 > 54^2): no ball fits, and it is refused as a
    // rail leaving its face.
    for r in [38.0_f64, 40.0] {
        let cx = -54.0 + (det::powi(18.0 + r, 2) - det::powi(r - 25.0, 2)).sqrt();
        assert!(cx > 0.0, "r {r}: the contact {cx} lies past x = 0");
        let b = arm_and_boss();
        let e = edge_at(&b, [-36.0, -65.0, height / 2.0]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge {
                why: Some(RoomReason::RailLeavesFace),
                ..
            }) => {}
            other => panic!("r {r}: {other:?}"),
        }
    }
}

/// The arm and boss with the boss standing (#15767 case 2, SolidCraft #15641's test9): the arm of
/// [`arm_and_boss`] joined with the boss's cylinder, radius 18 about B = (-54, -90) and 20 tall,
/// whose foot on the arm's top z = 5 is rounded 5 (the foot round: the torus of tube radius 5
/// about the circle of radius 23 at z = 10 about B's axis, which touches the top along the
/// contact circle of radius 23 at z = 5), then the arm's inner corner C = (-36, -65) rounded `r4`
/// (the cylinder of radius `r4` about A = (-36 + r4, -65 - r4)). The arm's top then ends on
/// x = -36 at the contact circle, at W = (-36, -90 + sqrt(205), 5), and the side x = -36 runs on
/// past W into the foot round tangentially.
fn arm_boss_and_foot_round(r4: f64) -> Body {
    let boss = make_cylinder([-54.0, -90.0, 0.0], 18.0, 20.0).unwrap();
    let b = boolean(arm_and_boss(), boss, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let foot = edge_at(&b, [-54.0, -72.0, 5.0]);
    blend(&b, Blend::Round, &[foot], &[5.0], &[], Corners::Filled).unwrap();
    let corner = edge_at(&b, [-36.0, -65.0, 2.5]);
    blend(&b, Blend::Round, &[corner], &[r4], &[], Corners::Filled).unwrap();
    b
}

/// W's y: the arm's top ends on x = -36 where it meets the contact circle, 18 from B's axis in x.
fn top_end_on_side() -> f64 {
    -90.0 + 205.0_f64.sqrt()
}

/// The rim of the arm's top on [`arm_boss_and_foot_round`], a smooth chain: its edges on y = -65,
/// on the corner's round and on x = -36 (from the corner's round to W), then on from W the edge
/// between x = -36 and the foot round, down to (-36, -90, 10). That last one is a plane-torus
/// intersection, a spline fitted to it, found by its point halfway round the tube (23 - 5 / sqrt 2
/// from B's axis) within its fit ([`edge_near`]).
fn top_rim(b: &Body, r4: f64) -> Vec<usize> {
    use std::f64::consts::FRAC_1_SQRT_2;
    let rho = 23.0 - 5.0 * FRAC_1_SQRT_2;
    [
        [-15.5, -65.0, 5.0],
        [
            -36.0 + r4 - r4 * FRAC_1_SQRT_2,
            -65.0 - r4 + r4 * FRAC_1_SQRT_2,
            5.0,
        ],
        [-36.0, (-65.0 - r4 + top_end_on_side()) / 2.0, 5.0],
        [
            -36.0,
            -90.0 + (rho * rho - 18.0 * 18.0).sqrt(),
            10.0 - 5.0 * FRAC_1_SQRT_2,
        ],
    ]
    .iter()
    .map(|&p| edge_near(b, p))
    .collect()
}

/// The ball of radius `d` with centre at (`x`, `y`) in plan that touches the foot round (the
/// torus of tube radius 5 about the circle of radius 23 at z = 10 about B): its centre and its
/// contact on the torus.
fn ball_on_foot_round(x: f64, y: f64, d: f64) -> ([f64; 3], [f64; 3]) {
    let (bx, by) = (-54.0, -90.0);
    let rho = (det::powi(x - bx, 2) + det::powi(y - by, 2)).sqrt();
    let reach = 5.0 + d;
    let z = 10.0 - (reach * reach - det::powi(23.0 - rho, 2)).sqrt();
    let q = [bx + 23.0 * (x - bx) / rho, by + 23.0 * (y - by) / rho, 10.0];
    let c = [x, y, z];
    let t = [
        q[0] + 5.0 / reach * (c[0] - q[0]),
        q[1] + 5.0 / reach * (c[1] - q[1]),
        q[2] + 5.0 / reach * (c[2] - q[2]),
    ];
    (c, t)
}

fn edge_near(b: &Body, p: [f64; 3]) -> usize {
    use solidcore::query::api_queries::edge_closest_point;
    let (k, brep) = common::kernel_copy(b);
    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
    let (i, d) = brep
        .edge_list()
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            (
                i,
                edge_closest_point(&k, &brep, e, q)
                    .unwrap()
                    .closest
                    .distance,
            )
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(d < 1e-4, "no edge near {p:?}: {d}");
    i
}

/// Whether the top's contact x = -36 - d of the ball rounding the rim `d` at V = (-36, -65 - r4),
/// where the corner's round meets x = -36, lies inside the contact circle: (18 - d)^2 + (25 - r4)^2
/// < 23^2. Along x = -36 the contact only nears B from V on, so the top is then narrower than the
/// round the whole length from V to W.
fn wholly_past(r4: f64, d: f64) -> bool {
    det::powi(18.0 - d, 2) + det::powi(25.0 - r4, 2) < 23.0 * 23.0
}

/// The rim of the arm's top rounded `d` along [`top_rim`] on [`arm_boss_and_foot_round`]: built,
/// valid at the full check, and its rails the closed forms, within the body's tolerance (each
/// rail is a curve fitted to the ball's traced contacts): on the corner's round, the ball's
/// centre r4 + d from A, before the top's contact (straight above it) meets the contact circle,
/// its contacts on the top and on the corner's round, r4 from A. Where [`wholly_past`], also
/// that contact meeting the contact circle, and on from there to V, and along x = -36 from V to
/// W, the ball's contacts on the foot round ([`ball_on_foot_round`]) and on the corner's round
/// or x = -36. (Elsewhere the rail along x = -36 rolls onto the foot round partway, in the
/// trace's own rollover: the foot round's edge's round runs on past W to where the top's contact
/// meets the contact circle. Its rail there lies about 1e-4 from the closed form, as before this
/// rollover was added, and is not checked here.) No volume: the round's faces on the foot round
/// bound no closed-form solid.
///
/// The model is built with the corpus's fix set ([`fixes`]; its foot round fails without it),
/// the rim's round with that set (`corpus`) or with none, solidcore's default. Without the
/// corpus's fixes the corner's round's piece on the foot round, which the trace's own rollover
/// traces again from the crossing (`ProcessRollOver`), lies up to about 1.2e-4 from the closed
/// form (r4 10, d 2) and is not checked; the rail rolled before the trace along x = -36 is.
fn assert_rim_round_builds(r4: f64, d: f64, corpus: bool) {
    use solidcore::query::api_queries::edge_closest_point;
    use std::f64::consts::{FRAC_PI_2, PI};
    fixes();
    let b = arm_boss_and_foot_round(r4);
    let rim = top_rim(&b, r4);
    if !corpus {
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    }
    let result = blend(&b, Blend::Round, &rim, &[d], &[], Corners::Filled);
    fixes();
    result.unwrap_or_else(|err| panic!("r4 {r4} d {d} corpus {corpus}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r4 {r4} d {d} corpus {corpus}: {report}");
    let (k, brep) = common::kernel_copy(&b);
    let tolerance = brep.tolerance();
    let on_rail = |p: [f64; 3], what: &str| {
        let q = solidcore::Vec3::new(p[0], p[1], p[2]);
        let distance = brep
            .edge_list()
            .iter()
            .map(|&e| {
                edge_closest_point(&k, &brep, e, q)
                    .unwrap()
                    .closest
                    .distance
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            distance < tolerance,
            "r4 {r4} d {d} corpus {corpus}: {what} {p:?} is {distance} from the nearest edge \
             (tolerance {tolerance})"
        );
    };
    // along x = -36, from V to W
    if wholly_past(r4, d) {
        let v = -65.0 - r4;
        let w = top_end_on_side();
        for f in [0.1, 0.5, 0.9] {
            let y = v + (w - v) * f;
            let (c, t) = ball_on_foot_round(-36.0 - d, y, d);
            on_rail(t, "the contact on the foot round");
            on_rail([-36.0, y, c[2]], "the contact on x = -36");
        }
    }
    // on the corner's round: the top's contact A + (r4 + d) u(th) at z = 5 meets the contact
    // circle where |A - B + (r4 + d) u|^2 = 23^2, that is m cos(th - phi) = (23^2 - m^2 -
    // (r4 + d)^2) / (2 (r4 + d)), with m and phi A - B's length and angle
    let (ax, ay) = (-36.0 + r4, -65.0 - r4);
    let reach = r4 + d;
    let (px, py) = (ax + 54.0, ay + 90.0);
    let m = (px * px + py * py).sqrt();
    let cosine = (23.0 * 23.0 - m * m - reach * reach) / (2.0 * reach * m);
    let cross = det::atan2(py, px) + det::acos(cosine);
    assert!(
        cross > FRAC_PI_2 && (cross < PI) == wholly_past(r4, d),
        "r4 {r4} d {d}: crossing at {cross}"
    );
    let along = |th: f64, r: f64| (ax + r * det::cos(th), ay + r * det::sin(th));
    let before = (FRAC_PI_2 + cross.min(PI)) / 2.0;
    let (x, y) = along(before, reach);
    on_rail([x, y, 5.0], "the contact on the top");
    let (x, y) = along(before, r4);
    on_rail([x, y, 5.0 - d], "the contact on the corner's round");
    if wholly_past(r4, d) {
        let (x, y) = along(cross, reach);
        on_rail([x, y, 5.0], "the crossing of the contact circle");
    }
    // the corner's round's piece on the foot round, traced in the trace's own rollover
    // (`ProcessRollOver`): checked with the corpus's fixes only
    if wholly_past(r4, d) && corpus {
        for f in [0.25, 0.5, 0.75] {
            let th = cross + (PI - cross) * f;
            let (x, y) = along(th, reach);
            let (c, t) = ball_on_foot_round(x, y, d);
            on_rail(t, "the contact on the foot round");
            let (x, y) = along(th, r4);
            on_rail([x, y, c[2]], "the contact on the corner's round");
        }
    }
}

/// #15767 case 2: where [`wholly_past`], the round's rail on the arm's top along x = -36 lies off
/// the top the whole length, past the foot round's smooth edge; it is rolled over onto the foot
/// round before the trace, and the corner's round's rail rolls onto the foot round where it
/// meets the contact circle, joining it at V. Before, with the corpus's fixes, it was refused
/// as having no room after the trace ([`Error::NoRoom`], or [`Error::TooLarge`] with its rail
/// leaving its face; SolidCraft reports the fit 1.476 at r4 = 9), and without them it failed in
/// the trace's rollover (upstream's unimplemented tangent case, status 1001).
#[test]
fn a_rim_round_whose_rail_lies_wholly_on_the_foot_round_rolls_onto_it() {
    for (r4, d) in [(9.0, 1.6), (9.0, 2.0), (9.0, 2.5), (10.0, 1.4), (10.0, 2.0)] {
        assert!(wholly_past(r4, d), "r4 {r4} d {d}");
        for corpus in [true, false] {
            assert_rim_round_builds(r4, d, corpus);
        }
    }
}

/// Controls: where the top's contact at V lies outside the contact circle, the rail stays on the
/// top at V and rolls onto the foot round partway along x = -36 (the trace's own rollover), as
/// before. (8, 2.5) is the limit: 15.5^2 + 17^2 = 529.25, a quarter over 23^2.
#[test]
fn a_rim_round_partly_on_the_top_rolls_onto_the_foot_round_partway() {
    for (r4, d) in [(8.0, 2.0), (8.0, 2.5), (9.0, 1.4)] {
        assert!(!wholly_past(r4, d), "r4 {r4} d {d}");
        for corpus in [true, false] {
            assert_rim_round_builds(r4, d, corpus);
        }
    }
}

/// SolidCraft #36528: a post of radius 10 from z = 0 to 20 with a side boss of radius 5.8 about
/// the line x = 0, z = 10, out to y = -20, its foot rounded 4, then both rims of the post rounded
/// `r`.
///
/// The foot round's ball rolls outside both cylinders, 10 + 4 from the post's axis and 5.8 + 4
/// from the boss's, so its centres run along
///
///   S(t) = (x, -sqrt(14^2 - x^2), 10 + 9.8 sin t),  x = 9.8 cos t,
///
/// and the foot round is the tube of radius 4 about S, touching the post at 10 / 14 of the way
/// out to S. The upper rim's ball has its centre at z = 20 - r and rolls on the post until its
/// contact there, at that height, comes to the foot round's edge: where 9.8 sin t = 10 - r, at
///
///   x = 10/14 sqrt(9.8^2 - (10 - r)^2),  y = -10/14 sqrt(14^2 - 9.8^2 + (10 - r)^2)
///
/// (r 3.7: 5.3619, -8.4410; r 4.1: 5.5893, -8.2922) and at -x. Between the two it rolls on the
/// foot round, 4 + r from S. By symmetry S's nearest point at x = 0 is its top (0, -14, 19.8), so
/// the centre there is at y = -14 + sqrt((4 + r)^2 - (r - 0.2)^2), and the contact is r / (4 + r)
/// of the way from it to S (r 3.7: 0, -10.4371, 17.9818; r 4.1: 0, -10.4942, 17.8741). The lower
/// rim is the mirror image in z = 10.
///
/// The foot round's edge is an inner loop of the post's side, so the foot round was taken for the
/// wall of a cut in the rim round's band and intersected with that round, which only touches it
/// along the contact line. What the intersection traced beside the line was a crease to trim
/// the round at.
fn assert_rims_past_a_rounded_side_boss_build(sizes: &[f64]) {
    use solidcore_ops::affine::{rotation, translation};
    fixes();
    for &r in sizes {
        let boss = make_cylinder([0.0; 3], 5.8, 20.0).unwrap();
        // its axis turned from +Z to -Y
        boss.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], PI / 2.0).unwrap())
            .unwrap();
        boss.transform(&translation([0.0, 0.0, 10.0]).unwrap())
            .unwrap();
        let post = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
        let b = boolean(post, boss, BooleanOp::Union).unwrap().unwrap();
        let foot = edge_near(&b, [0.0, -10.0, 15.8]);
        blend(&b, Blend::Round, &[foot], &[4.0], &[], Corners::Filled).unwrap();
        let rims = [
            edge_at(&b, [-8.0, -6.0, 20.0]),
            edge_at(&b, [-8.0, -6.0, 0.0]),
        ];
        blend(&b, Blend::Round, &rims, &[r, r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");

        let rise = 10.0 - r;
        let x = 10.0 / 14.0 * (9.8 * 9.8 - rise * rise).sqrt();
        let y = -10.0 / 14.0 * (196.0 - 9.8 * 9.8 + rise * rise).sqrt();
        let reach = 4.0 + r;
        let centre = -14.0 + (reach * reach - det::powi(r - 0.2, 2)).sqrt();
        let middle = [
            0.0,
            centre + r / reach * (-14.0 - centre),
            20.0 - r + r / reach * (r - 0.2),
        ];
        for lower in [false, true] {
            let at = |p: [f64; 3]| [p[0], p[1], if lower { 20.0 - p[2] } else { p[2] }];
            for side in [-x, x] {
                let crossing = at([side, y, 20.0 - r]);
                let off = nearest_vertex(&b, crossing);
                assert!(off < 1e-4, "r {r}: no vertex at {crossing:?} ({off})");
            }
            // the contact line passes the middle (within `edge_near`'s 1e-4)
            edge_near(&b, at(middle));
        }
    }
}

/// Sizes at which the trimmed round did not sew into the body (status 1001).
#[test]
fn rim_rounds_that_roll_onto_a_side_boss_s_foot_round_partway_sew_in() {
    assert_rims_past_a_rounded_side_boss_build(&[2.5, 3.7, 4.1]);
}

/// Sizes at which SolidCraft 0.70 got the trimmed round in, but not as a closed solid (1, 3.5) or
/// with scrap faces beside the contact line (3.9).
#[test]
fn rim_rounds_that_roll_onto_a_side_boss_s_foot_round_partway_close() {
    assert_rims_past_a_rounded_side_boss_build(&[1.0, 3.5, 3.9]);
}

/// A real miss between the sections that propose the rollover (#15767 review): the foot round
/// is cut by a slot 0.04 wide and 2 deep, from the top z = 5 up through the foot round, across
/// x = -38.6 to -36.3 at y = `ys`, halfway between two of the 17 sections along x = -36 (0.105
/// apart at r4 = 9), so its floor is the top reaching under the ball's contact x = -38. At every
/// section the contact lies off the top and the foot round carries the ball, and the rail is
/// rolled onto the foot round; in the slot the foot round is cut away, and the rail rolled onto
/// it crosses the slot's edges. The rail on the top crosses the slot's rims, cliffs: the cliff
/// overflow (the only path since tangency-labs/solidcraft#13841, as it was with the corpus's
/// fixes) takes it before the trim. The overflowing rim edge beside the slot, from (-36, -74)
/// to (-36, w), goes first with its neighbour toward the boss; its end at w is an End there,
/// and the trace past it runs on to where the rails meet at (-36, -90, 10). Its rail on the
/// foot round leaves the face at the slot, between the edge's ends: the blend is refused as
/// its rail leaving its face ([`RoomReason::RailLeavesFace`]), found for that edge (`at` is
/// the edge's middle). Before tangency-labs/solidcraft#16686 the trace's last section
/// there, 1.66e-5 wide, did not skin (the rails' ends were not made to meet), and the pass
/// failed internally with status 1001. The fit size is not pinned: it is named above the
/// size asked (3.25 for 2), tangency-labs/solidcraft#16782.
///
/// With the offset's extension the default, the round on x = -36 and the foot round is
/// refused before that judgement: the foot round is tangent to the plane x = -36 at
/// (-36, -90, 10), the ball's two contacts meet there (the section has width 0), and the
/// trace runs on through that point into both extensions. A section of width 0 is
/// singular in the definition, so its certificate's enclosure there is unbounded and its
/// work budget runs out ([`Error::BlendNotCertified`], 234 halvings over 316 stations; the
/// same on main with every fix on). The part is still refused. The trace should end where
/// the rails meet, and the refusal is then the rail leaving its face again.
///
/// That was so until tangency-labs/solidcraft#22796. Now only the rim edge beside the slot
/// goes first: the corner's round edge overflows alone (running on past its ends), not with
/// the other rim edges, which it runs on into, so it stays with them. Their pass is refused
/// as too large, naming a radius below the one asked, and that radius builds a valid body.
#[test]
fn a_rim_round_whose_top_reaches_the_contact_between_sections_is_not_built() {
    let r4 = 9.0;
    let d = 2.0;
    let (v, w) = (-65.0 - r4, top_end_on_side());
    let step = (v - w) / 16.0;
    let ys = v - 8.5 * step;
    let width = 0.04;
    assert!(width < step / 2.0, "the slot lies between two sections");
    let round = |d: f64| {
        fixes();
        let b = arm_boss_and_foot_round(r4);
        let slot = make_box([-38.6, ys - width / 2.0, 5.0], [2.3, width, 2.0]).unwrap();
        let b = boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let rim = top_rim(&b, r4);
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        let result = blend(&b, Blend::Round, &rim, &[d], &[], Corners::Filled);
        fixes();
        result.map(|_| b)
    };
    let fit = match round(d) {
        Err(Error::TooLarge { size, .. }) if size > 0.0 && size < d => size,
        other => panic!("the slot between the sections: {:?}", other.err()),
    };
    let b = round(fit).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// The largest round at C that builds on the arm and boss, in closed form. The ball touches
/// y = -65 and rolls on the boss: its centre is at (x, -65 - r), 18 + r from B = (-54, -90), so
/// (x + 54)^2 + (r - 25)^2 = (18 + r)^2, that is (x + 54)^2 = 86 r - 301, and its contact on
/// y = -65 is straight above it at x = -54 + sqrt(86 r - 301). That contact grows with r and stays
/// on the face y = -65 (x from -36 to 0) while sqrt(86 r - 301) <= 54: r <= (54^2 + 301) / 86 =
/// 3217 / 86. Its contact on the boss lies past the side's end and short of the boss's bottom
/// for every r > 25, and the side's own boundary (its end y = -90 at r = 25) does not bound it:
/// the side is consumed, its rail rolled over onto the boss.
const BOSS_ROUND_FITS: f64 = 3217.0 / 86.0;

/// A round at C too large for the face y = -65 is refused as its rail leaving its face, and the
/// refusal names the largest size at which its rails stay on the faces it rolls on, y = -65 and
/// the boss it rolled onto: the closed form [`BOSS_ROUND_FITS`], open, so the size next under it
/// that a search for the largest takes, inside the fit margin (the bound of the convex case
/// above). Not the width of the side it rolled off (25, less the
/// margin), at which it builds. The named size builds, as do radii between the built ones and
/// it, with the closed-form rails and volume.
#[test]
fn a_boss_round_too_large_names_the_size_that_fits_the_boss() {
    fixes();
    // the closed form puts the contact on y = -65 at that face's end, x = 0
    let at = -54.0 + (86.0 * BOSS_ROUND_FITS - 301.0).sqrt();
    assert!(at.abs() < 1e-12, "the closed form's contact {at}");
    let height = 5.0;
    let mut named = Vec::new();
    for r in [38.0_f64, 40.0] {
        let b = arm_and_boss();
        let e = edge_at(&b, [-36.0, -65.0, height / 2.0]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge {
                size,
                why: Some(RoomReason::RailLeavesFace),
                ..
            }) => {
                assert!(
                    size < BOSS_ROUND_FITS && size > BOSS_ROUND_FITS - 0.02,
                    "r {r}: fit {size}, the closed form {BOSS_ROUND_FITS}"
                );
                // exactly: the size next under the closed form that a search for the largest
                // takes (its steps are 0.01 for these rounds), inside the fit margin (a
                // thousand of the edge's tolerances, 0.01) the kernel's estimate keeps
                // (#27832: the refusal named 37.397 and the search then built 37.4)
                assert!(
                    (size - 37.4).abs() < 1e-9,
                    "r {r}: fit {size}, the closed form {BOSS_ROUND_FITS}"
                );
                named.push(size);
            }
            other => panic!("r {r}: {other:?}"),
        }
    }
    for r in [32.0, 34.0, 36.0, 37.0, 37.4] {
        assert!(r < BOSS_ROUND_FITS);
        assert_boss_round_builds(r);
    }
    for size in named {
        assert_boss_round_builds(size);
    }
}

/// SolidCraft's fuzz `atomic_commands` seed 2: its body `b27` as the rig's export gives it, and
/// the record's canonical order (edge 28 is at record index 28).
fn b27() -> (Body, solidcore_ops::Order) {
    use std::io::Read;
    fixes();
    let gz: &[u8] = include_bytes!("data/atomic_seed2_b27.bodies.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: solidcore_record::brep::Brep =
        serde_json::from_value(records["b27"].take()).unwrap();
    let (input, order) = Body::from_record(&record, true).unwrap();
    input.copy_with_order(&order).unwrap()
}

/// Edge 28 of `b27` rounded `r` alone, on a fresh copy of the body; the body when it builds.
fn b27_edge_28(r: f64) -> Result<Body, Error> {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    let (body, order) = b27();
    blend_ordered(
        &body,
        &order,
        Blend::Round,
        &[28],
        &[r],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .map(|_| body)
}

/// The fit margin: a thousand of edge 28's tolerance, 1e-5.
const B27_FIT_MARGIN: f64 = 1000.0 * 1e-5;

/// In closed form, the radius above which no ball touching both of edge 28's faces lies
/// between the edge's ends. Edge 28 is the crease of an R3 convex round (the cylinder about
/// the line x = 3, z = 4.5 along y, between the planes x = 0 and z = 7.5, which it meets
/// tangentially along x = 0, z = 4.5 and x = 3, z = 7.5) with a spherical pocket (radius 10
/// about C = (2.5, 50, 0)). Its end V = (0, 50 - sqrt(73.5), 4.5) on the plane x = 0 has
/// tangent `n_cyl x n_sphere` = (-1, 0, 0) x (V - C), along (0, 4.5, sqrt(73.5)): its End's
/// plane is 4.5 (y - `V_y`) + sqrt(73.5) (z - 4.5) = 0. A ball of radius r touching the round
/// along its far tangent edge (x = 3, z = 7.5) has its centre at (3, y, 7.5 - r), and touching
/// the pocket from outside |centre - C| = 10 + r: (y - 50)^2 = (10 + r)^2 - 0.25 - (7.5 - r)^2
/// = 43.5 + 35 r. That centre lies in V's plane where
/// 4.5 (sqrt(73.5) - sqrt(43.5 + 35 r)) + sqrt(73.5) (3 - r) = 0, i.e.
/// (7.5 - r)^2 73.5 / 20.25 = 43.5 + 35 r, i.e. 98 r^2 - 2415 r + 4338 = 0, whose smaller
/// root is (2415 - sqrt(4131729)) / 196 = 1.950686...
fn b27_edge_28_cutoff() -> f64 {
    (2415.0 - 4_131_729.0_f64.sqrt()) / 196.0
}

/// Edge 28 of `b27` rounded at or above the cutoff (and up to r 3, where the round's offset
/// collapses onto its axis) is refused: every ball on its faces lies past its end on x = 0,
/// so the round has no section between its ends. It used to fail with status 1001 (at 2.99
/// with no cross sections to trace from, at 2.5 to 1.97 on the End's cap edge, its rail 0.81
/// off the cap's plane), and r 3's refusal named 2.99, saying any radius below 3 rolls. Each
/// refusal now names the closed-form cutoff less the fit margin. Below r 3 the kernel's
/// reason is `EndRollsIntoSmoothEnd`, which ops names no `RoomReason` for.
#[test]
fn a_round_whose_every_ball_lies_past_an_end_names_the_radius_that_has_a_section() {
    let want = b27_edge_28_cutoff() - B27_FIT_MARGIN;
    for (r, reason) in [
        (3.0, Some(RoomReason::OffsetCollapses)),
        (2.99, None),
        (2.5, None),
        (2.0, None),
        (1.97, None),
    ] {
        match b27_edge_28(r) {
            Err(Error::TooLarge { size, why, .. }) => {
                assert_eq!(why, reason, "r {r}");
                assert!((size - want).abs() <= 1e-9, "r {r}: {size} against {want}");
            }
            Err(e) => panic!("r {r}: {e:?}"),
            Ok(_) => panic!("r {r}: built"),
        }
    }
}

/// The premise of those refusals, sampled across the whole of the R3 round: below r 3 and at
/// or above the cutoff, the ball touching the round at angle t about its axis (t from 90
/// degrees, its tangent edge z = 7.5, to 180, its tangent edge x = 0) and the pocket from
/// outside has its centre past the End's plane at V = (0, 50 - sqrt(73.5), 4.5), at 4001
/// angles each. Below the cutoff the ball on the tangent edge z = 7.5 is on the span's side.
#[test]
fn every_ball_on_the_r3_round_lies_past_the_end_at_or_above_the_cutoff() {
    let rc = b27_edge_28_cutoff();
    let vy = 50.0 - 73.5_f64.sqrt();
    // the End's plane through V, its normal along the edge into the span
    let past = |c: [f64; 3]| -(4.5 * (c[1] - vy) + 73.5_f64.sqrt() * (c[2] - 4.5));
    let centre = |r: f64, t: f64| {
        let (x, z) = (3.0 + (3.0 - r) * det::cos(t), 4.5 + (3.0 - r) * det::sin(t));
        let y = 50.0 - (det::powi(10.0 + r, 2) - det::powi(x - 2.5, 2) - z * z).sqrt();
        [x, y, z]
    };
    for r in [rc, 1.97, 2.0, 2.5, 2.99] {
        for i in 0..=4000 {
            let t = PI / 2.0 + PI / 2.0 * f64::from(i) / 4000.0;
            let d = past(centre(r, t));
            assert!(d >= -1e-12, "r {r}, t {t}: {d} on the span's side");
        }
    }
    assert!(past(centre(rc - B27_FIT_MARGIN, PI / 2.0)) < 0.0);
}

/// The size those refusals name builds a valid solid that is smaller than the input, its rails
/// on the faces it rolls on, and so does 1.94. Both failed with "negative interval" in the
/// rails' trim (#15905). Just below the cutoff the section at the end on x = 0 is solved with
/// its centre in the End's plane, but the rail on the R3 round crosses that plane only some
/// 60 degrees round the round from it (the round runs across the cylinder there, nearly in
/// the plane), on the trace's extension back from its start. On the closed curve the offsets
/// meet in, the extension past the end had stopped at the trace's domain, short of the start,
/// keeping 250 of the gap's 351 degrees, and the extension back kept half of the rest: the
/// rail's only crossing of the plane was 67 degrees past the other end, and the trim's
/// interval was inverted. Each end now keeps what it keeps when the extension past the end
/// closes. (Between 1.945 and the cutoff the trim now succeeds, and the End's cap is built
/// there too: [`a_round_in_the_sliver_below_the_cutoff_builds_its_end_cap`].)
#[test]
fn the_size_the_past_an_end_refusal_names_builds() {
    let (input, _) = b27();
    let before = input.volume(1e-9).unwrap();
    for r in [b27_edge_28_cutoff() - B27_FIT_MARGIN, 1.94] {
        let made = b27_edge_28(r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(made.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let after = made.volume(1e-9).unwrap();
        assert!(after > 0.0 && after < before, "r {r}: {after} of {before}");
        assert_b27_rails_on_faces(&input, &made, r, 1e-5);
    }
}

/// A radius part of whose round lies between the edge's ends is not refused as rolling past
/// an end, and builds (1.9 and 1.7: the ball touching the R3 round on its tangent edge
/// z = 7.5 lies on the span's side of the End's plane on x = 0, by the closed form of
/// [`b27_edge_28_cutoff`]; the ball rolls on the R3 round near that end and over the
/// tangent edge onto z = 7.5 towards the other).
#[test]
fn a_round_partly_between_the_ends_is_not_refused_past_an_end() {
    let (input, _) = b27();
    for r in [1.9, 1.7] {
        assert!(r < b27_edge_28_cutoff());
        let made = b27_edge_28(r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(made.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_b27_rails_on_faces(&input, &made, r, 1e-5);
    }
}

/// The arm and boss of [`arm_and_boss`] with the boss standing 20 tall over the 5 thick arm
/// (SolidCraft #15641's test9: its boss rises from the arm's base plane past the arm's top face):
/// the cylinder of radius 18 about B from z = 0 to 20, joined to the arm. `seam_deg`: the angle
/// about B its seam runs up at, built as a swept circle; `None`: the cylinder `make_cylinder`
/// makes, whose seam runs up at 0 degrees, through the tangent edge's line (-36, -90), as
/// test9's does.
fn arm_and_tall_boss(seam_deg: Option<f64>) -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::create_arc;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let boss = match seam_deg {
        None => make_cylinder([-54.0, -90.0, 0.0], 18.0, 20.0).unwrap(),
        Some(seam) => common::built(|k| {
            let circle = KCurve::from(create_arc(
                Point3::new(-54.0, -90.0, 0.0),
                18.0,
                seam - 360.0,
                seam,
            )?);
            create_linear_sweep(
                k,
                &[Some(&circle)],
                solidcore::Vec3::new(0.0, 0.0, 1.0),
                20.0,
                true,
            )
        }),
    };
    boolean(arm_and_boss(), boss, BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// A round past a side running into a boss that stands taller than the arm (#15767 case 1):
/// the rolled contact line on the boss meets the arm's top plane z = 5 inside the boss's face,
/// at angle theta2 < 0 about B, where the boss's foot edge on the arm's top face starts at
/// angle 0 and runs away from it (theta 0 -> 180 deg). The round ends there: the end rib runs
/// on z = 5 to that point, and a new edge on the boss face runs along the foot circle from it
/// back to (-36, -90, 5); the boss loses the strip between theta2 and 0 below z = 5 and keeps
/// everything above. Closed forms: the volume 5 (section + the round's area) + pi 18^2 15 (the
/// boss above the arm), and the boss face's area 2 pi 18 15 + pi 18 5 - 18 |theta2| 5. With the
/// boss seam at the tangent edge's line (test9's, and `make_cylinder`'s) the foot circle's
/// parameter starts at the new edge's end, and the rolled ball's section at the corner is
/// guessed on that seam; with the seam inside the removed strip the new edge runs through the
/// circle's closure.
#[test]
fn a_round_rolled_onto_a_taller_boss_ends_inside_the_boss_face() {
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore_record::brep::Surface as RecordSurface;
    fixes();
    let height = 5.0;
    let profile = 72.0 * 25.0 + 36.0 * 25.0 + PI * 18.0 * 18.0 / 2.0;
    // the seam at the tangent edge's line (make_cylinder's, test9's), a quarter turn on, at the
    // foot edge's far end (-72, -90), and inside the strip the round removes (theta2 < seam < 0:
    // 359 deg for r >= 26, 357 deg for r >= 28)
    for seam in [None, Some(90.0), Some(180.0), Some(359.0), Some(357.0)] {
        for r in [25.5_f64, 26.0, 27.0, 28.0, 30.0] {
            let b = arm_and_tall_boss(seam);
            let e = edge_at(&b, [-36.0, -65.0, height / 2.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("seam {seam:?} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "seam {seam:?} r {r}: {report}");
            // the ball's centre (cx, -65 - r) and its contact on the boss at theta2
            let cy = -65.0 - r;
            let cx = -54.0 + (det::powi(18.0 + r, 2) - det::powi(cy + 90.0, 2)).sqrt();
            let theta2 = det::atan2(cy + 90.0, cx + 54.0);
            assert!(theta2 < 0.0, "seam {seam:?} r {r}: theta2 {theta2}");
            let t2 = (
                -54.0 + 18.0 * det::cos(theta2),
                -90.0 + 18.0 * det::sin(theta2),
            );
            let (k, brep) = common::kernel_copy(&b);
            for (x, y) in [(cx, -65.0), t2] {
                for z in [0.5, 2.5, 4.5] {
                    let q = solidcore::Vec3::new(x, y, z);
                    let on_edge = brep.edge_list().iter().any(|&e| {
                        edge_closest_point(&k, &brep, e, q)
                            .unwrap()
                            .closest
                            .distance
                            < 1e-7
                    });
                    assert!(
                        on_edge,
                        "seam {seam:?} r {r}: no rail through ({x}, {y}, {z})"
                    );
                }
            }
            let v = b.volume(1e-9).unwrap();
            let expected = height * (profile + boss_round_area(r)) + PI * 18.0 * 18.0 * 15.0;
            assert!(
                (v - expected).abs() < 1e-6,
                "seam {seam:?} r {r}: volume {v}, expected {expected}"
            );
            // the boss's faces: those on the cylinder of radius 18 about B
            let (record, order) = b.to_record().unwrap();
            let mut boss_area = 0.0;
            let mut boss_faces = 0;
            for (i, face) in record.faces.iter().enumerate() {
                let RecordSurface::Cylinder { frame, radius } = &face.surface else {
                    continue;
                };
                if (radius - 18.0).abs() < 1e-9
                    && (frame.origin[0] + 54.0).abs() < 1e-9
                    && (frame.origin[1] + 90.0).abs() < 1e-9
                {
                    boss_area += b.face_area(&order, i, 1e-12).unwrap();
                    boss_faces += 1;
                }
            }
            assert!(boss_faces > 0, "seam {seam:?} r {r}: no face on the boss");
            let expected_area =
                2.0 * PI * 18.0 * 15.0 + PI * 18.0 * height - 18.0 * theta2.abs() * height;
            assert!(
                (boss_area - expected_area).abs() < 1e-6,
                "seam {seam:?} r {r}: boss area {boss_area}, expected {expected_area}"
            );
        }
    }
}

/// The rails of edge 28's round in `made`, checked against the closed forms of the faces it
/// rolls on: every edge the round made (no edge of `input` passes through its middle) that
/// lies, at 65 points, within `tol` of the R3 round's cylinder (about x = 3, z = 4.5 along y),
/// the pocket's sphere (radius 10 about (2.5, 50, 0)) or the plane z = 7.5 lies within that
/// face (the cylinder between its tangent edges x = 0 and z = 7.5, the plane past the tangent
/// edge x = 3). At least one lies on each: the round rolls on the R3 round and the pocket and
/// over the tangent edge onto z = 7.5. `tol` is the edge's tolerance (1e-5) where the rails
/// are that close, else the rail's own tolerance (the blend's approximation tolerance, 4e-5).
fn assert_b27_rails_on_faces(input: &Body, made: &Body, r: f64, tol: f64) {
    use solidcore::query::api_queries::{edge_closest_point, get_edges};
    let (ki, bi) = common::kernel_copy(input);
    let (k, b) = common::kernel_copy(made);
    let input_edges = get_edges(&bi).unwrap();
    let mut counts = [0; 3];
    for e in get_edges(&b).unwrap() {
        let edge = b.edge(e).unwrap();
        let curve = edge.curve.as_ref().unwrap();
        let ivl = edge.interval;
        let pts: Vec<_> = (0..=64)
            .map(|i| {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 64.0;
                curve.evaluate_point(&k, t).unwrap()
            })
            .collect();
        let old = input_edges.iter().any(|&f| {
            edge_closest_point(&ki, &bi, f, pts[32])
                .unwrap()
                .closest
                .distance
                <= 1e-5
        });
        if old {
            continue;
        }
        let on_cylinder = pts
            .iter()
            .all(|p| (det::hypot(p.x - 3.0, p.z - 4.5) - 3.0).abs() <= tol);
        let on_sphere = pts.iter().all(|p| {
            ((det::powi(p.x - 2.5, 2) + det::powi(p.y - 50.0, 2) + p.z * p.z).sqrt() - 10.0).abs()
                <= tol
        });
        let on_top = pts.iter().all(|p| (p.z - 7.5).abs() <= tol);
        if on_cylinder {
            counts[0] += 1;
            for p in &pts {
                assert!(
                    p.x <= 3.0 + tol && p.z >= 4.5 - tol,
                    "r {r}: a rail on the R3 round leaves it at {p:?}"
                );
            }
        }
        if on_sphere {
            counts[1] += 1;
        }
        if on_top {
            counts[2] += 1;
            for p in &pts {
                assert!(
                    p.x >= 3.0 - tol,
                    "r {r}: a rail on z = 7.5 leaves it at {p:?}"
                );
            }
        }
    }
    assert!(
        counts.iter().all(|&n| n > 0),
        "r {r}: rails on the R3 round, the pocket and z = 7.5: {counts:?}"
    );
}

/// Edge 28 of `b27` rounded 1.6 builds a valid solid (#15906). It failed with status 1001,
/// then reported as "the smooth end cap is not built": the End at the edge's end on x = 0
/// never built its edges. Its rail on the R3 round is the trace's Hermite approximation, whose spans the
/// trace accepts by a sampled check; it crosses the End's plane 1.9e-5 off the round, past
/// the round's zone (1e-5), so the rail end classified off its face and the End waited for a
/// rollover over the round's tangent edge x = 0 that never comes (the round rolls over only
/// its other tangent edge, z = 7.5, at the other end), in the rails' adjusted pass too. A rail
/// end off its face at the face's zone is now solved on the faces (the point of the round on
/// the End's plane where the ball touches it) and classified there. At 1.5 and 1.7 the crossing fell
/// within 1e-5 of the round; those builds are unchanged, and the three volumes fall as the
/// radius grows (a larger ball removes more of a convex edge).
#[test]
fn a_round_whose_rail_end_is_off_its_face_by_the_rails_tolerance_builds_its_end_cap() {
    let (input, _) = b27();
    let mut volume = input.volume(1e-9).unwrap();
    for r in [1.5, 1.6, 1.7] {
        let made = b27_edge_28(r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = made.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let after = made.volume(1e-9).unwrap();
        assert!(
            after > 0.0 && after < volume,
            "r {r}: {after} after {volume}"
        );
        volume = after;
        // the rails lie on their faces to the tolerance the trace builds them to
        assert_b27_rails_on_faces(&input, &made, r, 4e-5);
    }
}

/// Edge 28 of `b27` rounded in the band just below the cutoff (1.945 to 1.9505), where the
/// round is a sliver near the end on x = 0 and rolls over onto z = 7.5 for the rest, builds
/// valid solids (#15906). Once the rails' trim succeeded there (#15905), these failed as 1.6
/// did (then reported as "the smooth end cap is not built"): the End on x = 0 found its rail end on the R3 round
/// off the round by more than its zone and less than the rail's tolerance. The volumes fall as
/// the radius grows, and the rails lie on their faces to the rail's tolerance.
#[test]
fn a_round_in_the_sliver_below_the_cutoff_builds_its_end_cap() {
    let (input, _) = b27();
    let mut volume = input.volume(1e-9).unwrap();
    for r in [1.945, 1.948, 1.95, 1.9505] {
        assert!(r < b27_edge_28_cutoff());
        let made = b27_edge_28(r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = made.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let after = made.volume(1e-9).unwrap();
        assert!(
            after > 0.0 && after < volume,
            "r {r}: {after} after {volume}"
        );
        volume = after;
        assert_b27_rails_on_faces(&input, &made, r, 4e-5);
    }
}

/// [`arm_boss_and_foot_round`]'s body before its corner round: the arm and the 20 tall boss,
/// the boss's foot on the arm's top rounded 5, built with the corpus's fix set. The foot round
/// runs on past the arm's side x = -36 at the foot edge's end (-36, -90, 5): the side's plane
/// cuts it off, so the side carries a lobe above the top z = 5, between the tangent edge
/// x = -36, y = -90 (up to z = 10) and the plane-torus edge from W = (-36, -90 + sqrt 205, 5)
/// up to (-36, -90, 10). The top's edge on the side runs from C's top (-36, -65, 5) to W, and
/// W's edge between the top and the foot round (the contact circle, radius 23 about B) leaves W
/// back towards y = -65.
fn arm_boss_foot_only() -> Body {
    fixes();
    let boss = make_cylinder([-54.0, -90.0, 0.0], 18.0, 20.0).unwrap();
    let b = boolean(arm_and_boss(), boss, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let foot = edge_at(&b, [-54.0, -72.0, 5.0]);
    blend(&b, Blend::Round, &[foot], &[5.0], &[], Corners::Filled).unwrap();
    b
}

/// The arm's inner corner C = (-36, -65) rounded `r4` alone on [`arm_boss_foot_only`] (test9's
/// Fillet4 with its Fillet3 present), with the corpus's fix set (`corpus`) or none: built,
/// valid at the full check, its rails the lines along z through the ball's contacts
/// (-36 + r4, -65) on y = -65 and (-36, -65 - r4) on the side x = -36, and its volume the
/// input's plus the round's section r4^2 (1 - pi / 4) times the arm's height 5 (the notch it
/// fills is empty up to z = 5 and the round removes nothing). Past r4 = 25 - sqrt 205 (10.68)
/// the side's rail reaches z = 5 past W, inside the side's lobe under the foot round: its end
/// cap on z = 5 then has an edge on the side's plane from the rail's end to W, which is
/// checked too.
fn assert_corner_round_under_foot_round_builds(r4: f64, corpus: bool) {
    use solidcore::query::api_queries::edge_closest_point;
    let b = arm_boss_foot_only();
    let before = b.volume(1e-9).unwrap();
    let e = edge_at(&b, [-36.0, -65.0, 2.5]);
    if !corpus {
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    }
    let result = blend(&b, Blend::Round, &[e], &[r4], &[], Corners::Filled);
    fixes();
    result.unwrap_or_else(|err| panic!("r4 {r4} corpus {corpus}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r4 {r4} corpus {corpus}: {report}");
    let (k, brep) = common::kernel_copy(&b);
    let on_edge = |p: [f64; 3]| {
        let q = solidcore::Vec3::new(p[0], p[1], p[2]);
        brep.edge_list().iter().any(|&e| {
            edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                < 1e-7
        })
    };
    for (x, y) in [(-36.0 + r4, -65.0), (-36.0, -65.0 - r4)] {
        for z in [0.5, 2.5, 4.5] {
            assert!(
                on_edge([x, y, z]),
                "r4 {r4} corpus {corpus}: no rail through ({x}, {y}, {z})"
            );
        }
    }
    let w = top_end_on_side();
    if -65.0 - r4 < w {
        let y = (-65.0 - r4 + w) / 2.0;
        assert!(
            on_edge([-36.0, y, 5.0]),
            "r4 {r4} corpus {corpus}: no cap edge through (-36, {y}, 5)"
        );
    }
    let after = b.volume(1e-9).unwrap();
    let expected = before + 5.0 * r4 * r4 * (1.0 - PI / 4.0);
    assert!(
        (after - expected).abs() < 1e-6,
        "r4 {r4} corpus {corpus}: volume {after}, expected {expected}"
    );
}

/// #15767's band with the foot round (test9's Fillet4 alone, with Fillet3 present): past
/// r4 = 25 - sqrt 205 (10.68) the round's rail on the side x = -36 meets the top's plane z = 5
/// past the top's edge on the side, which ends at W where the foot round's contact circle
/// turns back from it, so the rail ends inside the side's lobe under the foot round. Before,
/// with the corpus's fixes the end corner failed (status 1001), and without them it was
/// refused, naming 10.68. Up to r4 = 25, where the rail reaches the side's tangent edge into
/// the boss.
#[test]
fn a_corner_round_whose_rail_ends_past_the_top_under_the_foot_round_builds() {
    for r4 in [10.8, 12.0, 15.0, 20.0, 24.0] {
        assert!(-65.0 - r4 < top_end_on_side());
        for corpus in [true, false] {
            assert_corner_round_under_foot_round_builds(r4, corpus);
        }
    }
}

/// Controls: below r4 = 25 - sqrt 205 (10.68) the rail on the side meets z = 5 on the top's
/// edge, short of W, and the round builds as before, with the same closed forms.
#[test]
fn a_corner_round_whose_rail_ends_on_the_top_s_edge_builds() {
    for r4 in [8.0, 10.0, 10.6, CORNER_ROUND_REACHES_W - 1e-3] {
        assert!(-65.0 - r4 > top_end_on_side());
        for corpus in [true, false] {
            assert_corner_round_under_foot_round_builds(r4, corpus);
        }
    }
}

/// The radius at which the corner round's rail on the side x = -36 meets z = 5 at W:
/// -65 - r4 = -90 + sqrt 205.
const CORNER_ROUND_REACHES_W: f64 = 25.0 - 14.317_821_063_276_353;

/// Width of the certified volume enclosure asked of the round built next to W: asked for 1e-2,
/// the enclosure stops at 0.16 there; the round adds 122.5.
const NEXT_TO_W_ENCLOSURE: f64 = 0.2;

/// The corner round `r4` on [`arm_boss_foot_only`] (or on `b`), with the corpus's fix set
/// (`corpus`) or none, under [`Contract::Proved`]: its result, the fix set restored after.
fn corner_round(b: &Body, r4: f64, corpus: bool) -> Result<(), Error> {
    let e = edge_at(b, [-36.0, -65.0, 2.5]);
    if !corpus {
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    }
    // proved: the contract under which a blend refuses rounds that cross
    let proved = BlendOptions {
        contract: Contract::Proved,
        ..BlendOptions::default()
    };
    let result = blend_with(b, Blend::Round, &[e], &[r4], &[], Corners::Filled, proved);
    fixes();
    result.map(|_| ())
}

/// Next to r4 = 25 - sqrt 205, where the rail meets z = 5 at W:
/// - 1e-3 past it, R = (-36, -65 - r4, 5) lies past W by 1e-3, 6.2e-4 inside the contact
///   circle, where the side's lobe under the foot round is 3.875e-8 thick (the torus on
///   x = -36 at R is at z = 5 + (5 - sqrt(25 - (23 - rho)^2)), rho = sqrt(18^2 + (y + 90)^2)).
///   The rail and the lobe's edge END there, 3.9e-8 apart: the rounds meet, they do not cross
///   (the corner round's material is at x >= -36, z <= 5, the foot round's at x <= -36,
///   z >= 5; they share only the side's segment from R to W on z = 5).
///   - The round builds, with the corpus's fixes or without them, as it does past W by more
///     ([`a_corner_round_whose_rail_ends_past_the_top_under_the_foot_round_builds`]): valid at
///     the full check, its rails on edges and its cap edge on z = 5 next to R, and the
///     kernel's certified enclosure of its volume, at most [`NEXT_TO_W_ENCLOSURE`] wide, holds
///     the closed form (the input's plus 5 r4^2 (1 - pi / 4)), as does the computed volume.
///     (The round adds 122.5: an enclosure that narrow rules out a round lost, doubled or
///     cut by more than that width.) Main refused it
///     as the rounds crossing at R: the joint there is judged by the vertex, left at W (1e-3
///     from R) under the vertex's tolerance, and the lobe's edge kept 4.6e-5 under a trim that
///     upstream's corner fix (`sm_FixUVTrimCurves`) had moved 1e-3 off its curve, uncovered.
///     Its tolerance now covers its trim (#18166), and the joint at R is seen.
///     The clean-up after filleting leaves the target's own edges and faces (WR-459, the
///     default since #21270): the rail and the lobe's edge then keep their tolerances
///     (4e-5, 4.6e-5) and end at that vertex, left at W with its tolerance 2e-3, 1e-3 from
///     where they meet at R. They meet at the vertex all the same: within its tolerance, the
///     zone in which the topology has its edges meet (`boundary_crossings`), so that is
///     their joint, as the geometry above says, not a crossing (#21270: refused as crossing
///     at R before, the false refusal this test pinned as main's outcome with the corpus).
/// - 5e-6 past it, within the body's tolerance (1e-5), R is not past W: the rail ends on the
///   top's edge as on main, and the round builds valid (its volume, MEASURED, 1.4e-5 from the
///   closed form, which the end at W within the tolerance does not bound).
#[test]
fn a_corner_round_whose_rail_meets_the_top_next_to_w_builds_where_the_rounds_meet() {
    let w = top_end_on_side();
    assert!((-65.0 - CORNER_ROUND_REACHES_W - w).abs() < 1e-12);
    for corpus in [true, false] {
        let r4 = CORNER_ROUND_REACHES_W + 1e-3;
        let b = arm_boss_foot_only();
        let before = b.volume(1e-9).unwrap();
        match (corpus, corner_round(&b, r4, corpus)) {
            (_, Ok(())) => {
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "r4 {r4} corpus {corpus}: {report}");
                let expected = before + 5.0 * r4 * r4 * (1.0 - PI / 4.0);
                let after = b.volume(1e-9).unwrap();
                let ry = -65.0 - r4;
                let (k, mut brep) = common::kernel_copy(&b);
                let on_edge = |brep: &solidcore::Brep, p: [f64; 3], within: f64| {
                    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
                    brep.edge_list().iter().any(|&e| {
                        solidcore::query::api_queries::edge_closest_point(&k, brep, e, q)
                            .unwrap()
                            .closest
                            .distance
                            < within
                    })
                };
                for (x, y) in [(-36.0 + r4, -65.0), (-36.0, ry)] {
                    for z in [0.5, 2.5, 4.5] {
                        assert!(
                            on_edge(&brep, [x, y, z], 1e-7),
                            "r4 {r4} corpus {corpus}: no rail through ({x}, {y}, {z})"
                        );
                    }
                }
                // The cap edge lies on z = 5 exactly (the top's plane). The foot round's contact
                // edge on the side, which the round keeps (its material is at z >= 5), runs
                // above it by (23 - rho)^2 / 10: 3.1e-8 a tenth of the way from R to W, so a
                // point there within 1e-9 of an edge is on the cap edge, not on that one.
                let near_r = ry + 0.1 * (w - ry);
                assert!(
                    on_edge(&brep, [-36.0, near_r, 5.0], 1e-9),
                    "r4 {r4} corpus {corpus}: no cap edge through (-36, {near_r}, 5)"
                );
                let e =
                    solidcore::mass::enclosure::enclose_volume(&k, &mut brep, NEXT_TO_W_ENCLOSURE)
                        .unwrap();
                assert!(
                    e.hi - e.lo <= NEXT_TO_W_ENCLOSURE,
                    "r4 {r4}: enclosure [{}, {}] wider than {NEXT_TO_W_ENCLOSURE}",
                    e.lo,
                    e.hi
                );
                assert!(
                    e.lo <= expected && expected <= e.hi,
                    "r4 {r4}: closed form {expected} outside [{}, {}]",
                    e.lo,
                    e.hi
                );
                assert!(
                    e.lo <= after && after <= e.hi,
                    "r4 {r4}: volume {after} outside [{}, {}]",
                    e.lo,
                    e.hi
                );
            }
            (_, other) => panic!("r4 {r4} corpus {corpus}: {other:?}"),
        }
        let r4 = CORNER_ROUND_REACHES_W + 5e-6;
        let b = arm_boss_foot_only();
        corner_round(&b, r4, corpus).unwrap_or_else(|e| panic!("r4 {r4} corpus {corpus}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r4 {r4} corpus {corpus}: {report}");
    }
}

/// #33644: from 1.5e-3 to 2e-2 past r4 = 25 - sqrt 205 the round was refused (status 1001),
/// though it built 1e-3 and 5e-2 past it. The side's lobe above the rail's end
/// R = (-36, -65 - r4, 5) is 5 - sqrt(25 - (23 - rho)^2) high, rho = sqrt(18^2 + (y + 90)^2):
/// 8.7e-8 at 1.5e-3, 1.5e-5 at 2e-2 and 9.7e-5 at 5e-2. The lobe's edge is fitted to 4.6e-5, so
/// R counted as on that edge, not in the side, and the end was made at W instead of R. A gap
/// that long closes only up to 1e-3 (100 of the body's tolerances).
///
/// Now each size builds valid, and adds the round's section r4^2 (1 - pi / 4) along the arm's
/// height 5 (the foot round is above z = 5, so the round takes nothing from it). 1e-3 and 5e-2
/// are the neighbours that built before; 3.4e-2 and 3.5e-2 are on either side of where the lobe
/// is as high as its edge's tolerance (4.5e-5 and 4.7e-5).
#[test]
fn a_corner_round_ending_just_past_w_builds_at_every_size() {
    let mut wrong = Vec::new();
    for past in [1e-3, 1.5e-3, 2e-3, 3e-3, 1e-2, 2e-2, 3.4e-2, 3.5e-2, 5e-2] {
        let r4 = CORNER_ROUND_REACHES_W + past;
        for corpus in [true, false] {
            let b = arm_boss_foot_only();
            let before = b.volume(1e-9).unwrap();
            if let Err(e) = corner_round(&b, r4, corpus) {
                wrong.push(format!("{past} past W, corpus {corpus}: {e:?}"));
                continue;
            }
            let report = b.check(CheckLevel::All).unwrap();
            if !report.is_valid() {
                wrong.push(format!("{past} past W, corpus {corpus}: {report}"));
            }
            let after = b.volume(1e-9).unwrap();
            let expected = before + 5.0 * r4 * r4 * (1.0 - PI / 4.0);
            // (a NaN volume is not close)
            let close = (after - expected).abs() < 1e-6;
            if !close {
                wrong.push(format!(
                    "{past} past W, corpus {corpus}: volume {after}, expected {expected}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #33644: just past W = (-36, -90 + sqrt 205, 5) the arm's top ends at W, and one edge, between
/// the corner round and the foot round, runs from there to the rail's end R = (-36, -65 - r4, 5).
///
/// The round's own end leaves R along the side and passes W at sqrt(r4^2 + d^2) - r4 (d from W to
/// R): 1.2e-6 at 5e-3, 1.9e-5 at 2e-2 and 5.4e-5 at 3.4e-2, nearer the top's line from W to R
/// than that edge's tolerance. So the top has no edge there. Three faces meet at W (the top and
/// the two rounds) and three at R (the side and the two rounds), so three edges meet at each,
/// and exactly one of them joins the two.
#[test]
fn a_corner_round_ending_just_past_w_meets_the_foot_round_in_one_edge() {
    for past in [5e-3, 2e-2, 3.4e-2] {
        let r4 = CORNER_ROUND_REACHES_W + past;
        let b = arm_boss_foot_only();
        corner_round(&b, r4, true).unwrap_or_else(|e| panic!("{past} past W: {e:?}"));
        let (_, brep) = common::kernel_copy(&b);
        // (the ends of the edges joined there are up to 5.4e-5 apart)
        let edges_at = |y: f64| {
            let p = solidcore::Vec3::new(-36.0, y, 5.0);
            let at: Vec<_> = brep
                .vertex_list()
                .iter()
                .copied()
                .filter(|&v| brep.vertex(v).unwrap().point.distance(p) < 1e-4)
                .collect();
            assert_eq!(at.len(), 1, "{past} past W: vertices at y = {y}");
            solidcore::topology::vertex::edges(&brep, at[0], None).unwrap()
        };
        let (at_w, at_r) = (edges_at(top_end_on_side()), edges_at(-65.0 - r4));
        assert_eq!((at_w.len(), at_r.len()), (3, 3), "{past} past W");
        let shared = at_w.iter().filter(|&e| at_r.contains(e)).count();
        assert_eq!(shared, 1, "{past} past W");
    }
}

/// #33644 on the mirror image of [`arm_boss_foot_only`] in x = 0: the arm's side is x = 36, its
/// inner corner (36, -65) and W = (36, -90 + sqrt 205, 5). Seen along the rounded edge the side
/// is now on its other hand, so it is the round's other rail that ends past W.
///
/// A reflection keeps every length and volume, so the round adds 5 r4^2 (1 - pi / 4) as before.
/// The sizes take in two more between those of
/// [`a_corner_round_ending_just_past_w_builds_at_every_size`]. With d from W to R, the side's
/// lobe at R is (d sqrt 205 / 23)^2 / 10 high: 6.2e-5 at 4e-2 and 7.8e-5 at 4.5e-2, above its
/// edge's tolerance 4.6e-5. The round's end passes W at d^2 / (2 r4): 7.5e-5 and 9.5e-5.
#[test]
fn a_corner_round_ending_just_past_w_builds_on_the_mirrored_part() {
    let mirror = [
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut wrong = Vec::new();
    for past in [1e-3, 1.5e-3, 2e-2, 3.4e-2, 4e-2, 4.5e-2, 5e-2] {
        let r4 = CORNER_ROUND_REACHES_W + past;
        let b = arm_boss_foot_only();
        b.transform(&mirror).unwrap();
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [36.0, -65.0, 2.5]);
        if let Err(e) = blend(&b, Blend::Round, &[e], &[r4], &[], Corners::Filled) {
            wrong.push(format!("{past} past W: {e:?}"));
            continue;
        }
        let report = b.check(CheckLevel::All).unwrap();
        if !report.is_valid() {
            wrong.push(format!("{past} past W: {report}"));
        }
        let after = b.volume(1e-9).unwrap();
        let expected = before + 5.0 * r4 * r4 * (1.0 - PI / 4.0);
        // (a NaN volume is not close)
        let close = (after - expected).abs() < 1e-6;
        if !close {
            wrong.push(format!(
                "{past} past W: volume {after}, expected {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A real miss next to the accepted case: [`arm_boss_foot_only`] with a hole 1 x 1 through the
/// side round R = (-36, -80, 5), from x = -37 to -30, so the rail of the corner round r4 = 15
/// meets z = 5 past W but off the side (in the hole), and the hole's edges on the side cross
/// the cap edge's place from W to R. The turned-back end is not taken, and main's outcome
/// stands: refused, with the corpus's fixes as its rail leaving its face (fit 14.49). Without
/// them the round is now refused the same way (the rails-fit judgement is no longer opt-in);
/// the retired upstream path named 10.68 instead, the size at which the rail first passes W.
/// The fit is a closed form: the rail on the side is the line x = -36, y = -65 - r4, z in
/// [0, 5], and the first boundary of the side it meets is the hole's edge y = -79.5 (z 4.5 to
/// 5), at r4 = 14.5; the refusal names that open bound less the fit margin, a thousand of the
/// corner edge's tolerances. That size builds: valid at the full check, and the volume the
/// input's plus the round's section r^2 (1 - pi / 4) times the arm's height 5 (the round's
/// region, y in [-65 - r, -65], stays above the hole's y <= -79.5). MEASURED: with the
/// membership conditions (R inside the side, no edge crossing W to R) removed, the turned-back
/// end is taken and the round without the corpus's fixes fails with status 1001 instead.
#[test]
fn a_corner_round_whose_rail_ends_past_w_off_the_side_is_refused_as_on_main() {
    let r4 = 15.0;
    let b = arm_boss_foot_only();
    let hole = make_box([-37.0, -80.5, 4.5], [7.0, 1.0, 1.0]).unwrap();
    let b = boolean(b, hole, BooleanOp::Subtract).unwrap().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(-65.0 - r4 < top_end_on_side());
    match corner_round(&b, r4, true) {
        Err(Error::TooLarge {
            why: Some(RoomReason::RailLeavesFace),
            ..
        }) => {}
        other => panic!("corpus: {other:?}"),
    }
    let e = edge_at(&b, [-36.0, -65.0, 2.5]);
    let (_, kb) = common::kernel_copy(&b);
    let margin = 1000.0 * solidcore::topology::edge::tolerance(&kb, kb.edge_list()[e]).unwrap();
    // the hole's edge y = -79.5 on the side meets the rail y = -65 - r4 at r4 = 14.5
    let want = 79.5 - 65.0 - margin;
    let size = match corner_round(&b, r4, false) {
        Err(Error::TooLarge {
            size,
            why: Some(RoomReason::RailLeavesFace),
            ..
        }) => size,
        other => panic!("no fixes: {other:?}"),
    };
    assert!(
        (size - want).abs() <= 1e-9,
        "no fixes: fit {size}, the closed form 14.5 less the fit margin {margin}: {want}"
    );
    let before = b.volume(1e-9).unwrap();
    corner_round(&b, size, false).unwrap_or_else(|e| panic!("no fixes, r4 {size}: {e:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "no fixes, r4 {size}: {report}");
    let after = b.volume(1e-9).unwrap();
    let expected = before + 5.0 * size * size * (1.0 - PI / 4.0);
    assert!(
        (after - expected).abs() < 1e-6,
        "no fixes, r4 {size}: volume {after}, expected {expected}"
    );
}

/// A real miss of the segment certificate alone: [`arm_boss_foot_only`] with a slot 1 x 1
/// through the side, y -78.5 to -77.5, z 4.5 to 5.5, from x = -37 to -30, between W
/// (y -75.68) and the rail's end R = (-36, -80, 5) of the corner round r4 = 15. R stays inside
/// the side, but the slot's edges on the side cross the cap edge's place from W to R, so the
/// turned-back end is not taken and main's outcome stands: without the corpus's fixes
/// refused, naming 10.68 (the closed form less the fit margin) and its reason, the end
/// overflowing the edge where the side meets the slot (the executive's typed reason, which
/// #20515 passes on; main left it unnamed); with them it fails as on main
/// (status 1001, not asserted beyond failing). MEASURED: with only the certificate removed,
/// the turned-back end is taken and the round without the corpus's fixes fails with status
/// 1001 instead.
#[test]
fn a_corner_round_whose_cap_edge_crosses_a_slot_in_the_side_is_refused_as_on_main() {
    let r4 = 15.0;
    let b = arm_boss_foot_only();
    let slot = make_box([-37.0, -78.5, 4.5], [7.0, 1.0, 1.0]).unwrap();
    let b = boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let w = top_end_on_side();
    assert!(
        -65.0 - r4 < -78.5 && -77.5 < w,
        "the slot lies between W and R"
    );
    assert!(corner_round(&b, r4, true).is_err(), "corpus: built");
    match corner_round(&b, r4, false) {
        Err(Error::TooLarge {
            size,
            why: Some(RoomReason::EndOverflowsSideEdge),
            ..
        }) => assert!(
            size < CORNER_ROUND_REACHES_W && size > CORNER_ROUND_REACHES_W - 1e-4,
            "no fixes: fit {size}, the closed form {CORNER_ROUND_REACHES_W} less the fit margin"
        ),
        other => panic!("no fixes: {other:?}"),
    }
}

/// #17590's part: a box x in [-40, 40], y in [-20, 20], z in [0, 30] with a boss of radius 5.5
/// about (0, -19), from z = 28 to 40, joined across the box's edge y = -20, z = 30. The boss
/// overhangs the side y = -20 and meets it along the line E, x = -[`boss_side_x`], from the top
/// z = 30 down to W at z = 28, where the boss's bottom face starts.
fn box_and_boss() -> Body {
    fixes();
    let b = make_box([-40.0, -20.0, 0.0], [80.0, 40.0, 30.0]).unwrap();
    let boss = make_cylinder([0.0, -19.0, 28.0], 5.5, 12.0).unwrap();
    boolean(b, boss, BooleanOp::Union).unwrap().unwrap()
}

/// Where the boss's wall crosses the side y = -20: x = ±sqrt(5.5^2 - 1).
fn boss_side_x() -> f64 {
    (5.5_f64 * 5.5 - 1.0).sqrt()
}

/// What the round `r` on [`box_and_boss`]'s edge y = -20, z = 30 takes, from x = -40 to the
/// boss's wall: its section (the corner's square less the quarter disc about (-20 + r, 30 - r))
/// at angle `phi` from the top, y = -20 + r - r sin phi, is r - r cos phi high and ends at
/// x = -sqrt(5.5^2 - (y + 19)^2) on the wall. Simpson's rule in `phi`, where the integrand is
/// smooth.
fn boss_edge_round_removed(r: f64) -> f64 {
    let f = |phi: f64| {
        let y = -20.0 + r - r * det::sin(phi);
        let end = -(5.5_f64 * 5.5 - det::powi(y + 19.0, 2)).sqrt();
        r * (1.0 - det::cos(phi)) * (end + 40.0) * r * det::cos(phi)
    };
    let n = 2000;
    let h = PI / 2.0 / f64::from(n);
    let mut sum = f(0.0) + f(PI / 2.0);
    for i in 1..n {
        sum += f64::from(if i % 2 == 1 { 4 } else { 2 }) * f(f64::from(i) * h);
    }
    sum * h / 3.0
}

/// #17590: the box's edge y = -20, z = 30 of [`box_and_boss`] rounded `r`, up to the boss. The
/// round's rail on the side runs at z = 30 - r: up to r = 2 it ends on E; past it, it meets E's
/// line at R = (-[`boss_side_x`], -20, 30 - r), below W, under the boss. The end face there is
/// the boss's wall, a cylinder whose ruling E is, and the edge leaving W on it is the boss's
/// bottom circle, square to E. The round ends on the wall continued below the boss's bottom,
/// with a cap edge from R to W on the side. Before, the end corner's patch on the wall failed:
/// "Fillet Corner Error: Corner Geometry Computation Failure" (status 1001), with the corpus's
/// fix set and with none. Now, with either, from r = 2.05 (a cap edge 0.05 long) to r = 6 (the
/// round's top rail, y = -14, still on the boss, which reaches y = -13.5): valid at the full
/// check, the round one face on its
/// exact cylinder with its rails the lines along x through (x, -20 + r, 30) and (x, -20, 30 - r),
/// the cap edge through R and W, and the volume the input's less [`boss_edge_round_removed`].
/// 10 faces, 24 edges and 16 vertices: the input's 9, 21 and 14 with the round's face; its two
/// rails, its two end curves and the cap edge in place of the rounded edge and E (the cap lies
/// on the boss's wall, one face with it); the rails' four ends, R one of them, in place of the
/// rounded edge's two. The shells are the input's.
///
/// Control: at r = 2 the rail ends at W itself (R not past W), the corner is main's, and the
/// round builds with one edge and one vertex fewer, 10, 23 and 15.
///
/// Only the edge left of the boss: its mirror, right of it, still fails (status 1001) on this
/// boss, on main as here.
#[test]
fn a_round_ending_at_a_boss_across_its_edge_ends_on_the_boss_s_wall_below_its_bottom() {
    for (r, topology) in [
        (2.0, (10, 23, 15)),
        (2.05, BOSS_EDGE_ROUND_TOPOLOGY),
        (3.0, BOSS_EDGE_ROUND_TOPOLOGY),
        (4.0, BOSS_EDGE_ROUND_TOPOLOGY),
        (5.0, BOSS_EDGE_ROUND_TOPOLOGY),
        (6.0, BOSS_EDGE_ROUND_TOPOLOGY),
    ] {
        for corpus in [true, false] {
            assert_round_into_boss_builds(
                box_and_boss,
                boss_side_x(),
                boss_edge_round_removed(r),
                topology,
                (r, corpus, -1.0),
            );
        }
    }
}

/// The topology of [`box_and_boss`] with its edge rounded past r = 2: faces, edges, vertices.
const BOSS_EDGE_ROUND_TOPOLOGY: (usize, usize, usize) = (10, 24, 16);

/// [`box_and_boss`] with a block x in [-5, 5], y in [-24, -16], z in [28, 40] for the boss: the
/// end face is the block's side x = -5, a plane, and the edge leaving W on it is the block's
/// bottom edge along y, square to E, not turned back.
fn box_and_block() -> Body {
    fixes();
    let b = make_box([-40.0, -20.0, 0.0], [80.0, 40.0, 30.0]).unwrap();
    let block = make_box([-5.0, -24.0, 28.0], [10.0, 8.0, 12.0]).unwrap();
    boolean(b, block, BooleanOp::Union).unwrap().unwrap()
}

/// The same with a block for the boss ([`box_and_block`]), up to r = 3.5 (the round's top rail
/// on the block's side, which ends at y = -16): its side x = -5 ends the round, and the round
/// takes its section r^2 (1 - pi / 4) along the 35 from x = -40 (or to x = 40). Before, as with
/// the boss (status 1001), with the corpus's fix set and with none; now built the same way, the
/// input's 12 faces, 30 edges and 20 vertices with the same changes.
#[test]
fn a_round_ending_at_a_block_across_its_edge_ends_on_the_block_s_side_below_its_bottom() {
    for r in [2.5, 3.0, 3.5] {
        for corpus in [true, false] {
            for side in [-1.0, 1.0] {
                assert_round_into_boss_builds(
                    box_and_block,
                    5.0,
                    35.0 * r * r * (1.0 - PI / 4.0),
                    BLOCK_EDGE_ROUND_TOPOLOGY,
                    (r, corpus, side),
                );
            }
        }
    }
}

/// The topology of [`box_and_block`] with its edge rounded past r = 2: faces, edges, vertices.
const BLOCK_EDGE_ROUND_TOPOLOGY: (usize, usize, usize) = (13, 33, 22);

/// #22188: chamfers on [`box_and_block`]'s edge y = -20, z = 30 past the side edge's end at
/// z = 28 (equal, 45-degree distance-angle, and unequal two-distance): before the fix,
/// `rail_passes_side_edge_end` rejected `FilletSurfaceGeneratorType::Linear` and the chamfer
/// failed with status 1001. Each builds valid with the exact prism volume removed, the same
/// 13 faces / 33 edges / 22 vertices topology as the round, and the cap edge on the side.
#[test]
fn a_chamfer_ending_at_a_block_across_its_edge_ends_on_the_block_s_side_below_its_bottom() {
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
    for &(d_top, d_side, angle_45) in &[(2.5, 2.5, false), (2.5, 2.5, true), (1.5, 3.0, false)] {
        for side in [-1.0, 1.0] {
            let what = format!("d_top {d_top} d_side {d_side} angle_45 {angle_45} side {side}");
            let b = box_and_block();
            let before = b.volume(1e-9).unwrap();
            let shells = common::kernel_copy(&b).1.shells().len();
            let e = edge_at(&b, [30.0 * side, -20.0, 30.0]);
            if angle_45 {
                chamfer_sides_facing(
                    &b,
                    &[e],
                    d_top,
                    ChamferSecond::Angle(PI / 4.0),
                    [0.0, 0.0, 1.0],
                )
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            } else if (d_top - d_side).abs() < 1e-12 {
                blend(&b, Blend::Chamfer, &[e], &[d_top], &[], Corners::Filled)
                    .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            } else {
                chamfer_sides_facing(
                    &b,
                    &[e],
                    d_top,
                    ChamferSecond::Distance(d_side),
                    [0.0, 0.0, 1.0],
                )
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            }
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            let (k, brep) = common::kernel_copy(&b);
            let counts = (
                brep.face_list().len(),
                brep.edge_list().len(),
                brep.vertex_list().len(),
            );
            assert_eq!(
                counts, BLOCK_EDGE_ROUND_TOPOLOGY,
                "{what}: faces, edges, vertices"
            );
            assert_eq!(brep.shells().len(), shells, "{what}: shells");
            let on_edge = |p: [f64; 3]| {
                let q = solidcore::Vec3::new(p[0], p[1], p[2]);
                brep.edge_list().iter().any(|&edge_id| {
                    edge_closest_point(&k, &brep, edge_id, q)
                        .unwrap()
                        .closest
                        .distance
                        < 1e-7
                })
            };
            for along in [35.0, 20.0, 10.0] {
                let x = along * side;
                for p in [[x, -20.0 + d_top, 30.0], [x, -20.0, 30.0 - d_side]] {
                    assert!(on_edge(p), "{what}: no rail through {p:?}");
                }
            }
            let z = (30.0 - d_side + 28.0) / 2.0;
            assert!(
                on_edge([5.0 * side, -20.0, z]),
                "{what}: no cap edge through z {z}"
            );
            let after = b.volume(1e-9).unwrap();
            let expected = before - 35.0 * 0.5 * d_top * d_side;
            assert!(
                (after - expected).abs() < 1e-6,
                "{what}: volume {after}, expected {expected}"
            );
        }
    }
}

/// A body with a vertical convex edge `(10, 10, 5) -> (10, 10, 15)` meeting a recess floor at
/// `z = 5` that drops down to `z = 2` at `y = 10 + side_edge_len`, so the side edge along `x = 10`
/// on the floor has length `side_edge_len` while the wall `x = 10` continues past it to `y = 20`.
fn widened_recess_floor_step(side_edge_len: f64) -> Body {
    fixes();
    let slab = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 5.0]).unwrap();
    let wall = make_box([10.0, 10.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
    let step = boolean(slab, wall, BooleanOp::Union).unwrap().unwrap();
    let deeper = make_box(
        [0.0, 10.0 + side_edge_len, 2.0],
        [10.0, 10.0 - side_edge_len, 3.0],
    )
    .unwrap();
    boolean(step, deeper, BooleanOp::Subtract).unwrap().unwrap()
}

/// #22188: a 1.5 x 45-degree chamfer (and equal / unequal chamfers and a 1.5 round) on a vertical
/// edge meeting a widened recess floor whose side edge stops at `W` shorter than 1.5 mm.
/// At `side_edge_len = 1.0`, the chamfer failed because `rail_passes_side_edge_end` rejected
/// `Linear`. At `side_edge_len = 0.2`, `past = 1.3 > 0.75 * 1.5 = 1.125`, so both chamfers and
/// rounds also failed because `finish_nx1_end` scaled `ext_dist` by `0.1` when `extend_edge` was
/// `None`. Both now build valid solids with the exact closed-form volume.
#[test]
fn a_chamfer_on_an_edge_meeting_a_widened_recess_floor_step_builds() {
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
    for side_edge_len in [1.0, 0.2] {
        let input_vol = 3000.0 - 30.0 * (10.0 - side_edge_len);
        // 1.5 equal chamfer, 1.5 x 45 deg chamfer, 1.5 x 2.5 unequal chamfer, and 1.5 round
        for case in 0..4 {
            let b = widened_recess_floor_step(side_edge_len);
            let before = b.volume(1e-9).unwrap();
            assert!(
                (before - input_vol).abs() < 1e-6,
                "side_edge_len {side_edge_len}: input volume {before} vs {input_vol}"
            );
            let e = edge_at(&b, [10.0, 10.0, 10.0]);
            let (d_x_wall, removed) = match case {
                0 => {
                    blend(&b, Blend::Chamfer, &[e], &[1.5], &[], Corners::Filled)
                        .unwrap_or_else(|err| panic!("len {side_edge_len} equal: {err:?}"));
                    (1.5, 10.0 * 0.5 * 1.5 * 1.5)
                }
                1 => {
                    chamfer_sides_facing(
                        &b,
                        &[e],
                        1.5,
                        ChamferSecond::Angle(PI / 4.0),
                        [-1.0, 0.0, 0.0],
                    )
                    .unwrap_or_else(|err| panic!("len {side_edge_len} 1.5x45: {err:?}"));
                    (1.5, 10.0 * 0.5 * 1.5 * 1.5)
                }
                2 => {
                    chamfer_sides_facing(
                        &b,
                        &[e],
                        2.5,
                        ChamferSecond::Distance(1.5),
                        [-1.0, 0.0, 0.0],
                    )
                    .unwrap_or_else(|err| panic!("len {side_edge_len} 2.5x1.5: {err:?}"));
                    (2.5, 10.0 * 0.5 * 2.5 * 1.5)
                }
                _ => {
                    blend(&b, Blend::Round, &[e], &[1.5], &[], Corners::Filled)
                        .unwrap_or_else(|err| panic!("len {side_edge_len} round: {err:?}"));
                    (1.5, 10.0 * 1.5 * 1.5 * (1.0 - PI / 4.0))
                }
            };
            let report = b.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "len {side_edge_len} case {case}: {report}"
            );
            let after = b.volume(1e-9).unwrap();
            let expected = before - removed;
            assert!(
                (after - expected).abs() < 1e-6,
                "len {side_edge_len} case {case}: volume {after}, expected {expected}"
            );
            let (k, brep) = common::kernel_copy(&b);
            let mid_y = 10.0 + 0.5 * (side_edge_len + d_x_wall);
            let q = solidcore::Vec3::new(10.0, mid_y, 5.0);
            let has_cap_edge = brep.edge_list().iter().any(|&edge_id| {
                edge_closest_point(&k, &brep, edge_id, q)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-7
            });
            assert!(
                has_cap_edge,
                "len {side_edge_len} case {case}: missing cap edge through (10, {mid_y}, 5)"
            );
        }
    }
}

/// An L-step `[0, 20] x [0, 20] x [0, 5]` + `[10, 20] x [0, 20] x [5, 10]` whose front-left corner
/// below the recess floor `z = 5` is bevelled by a plane through `V = (10, 0, 5)` (or its mirror at
/// `V = (10, 20, 5)` when `mirrored`), giving a four-edge vertex at `V` where one side edge lies on
/// the recess floor (`same == false`) and the other has the same convexity as the vertical edge
/// (`same == true`).
fn four_edge_recess_floor_vertex(mirrored: bool) -> Body {
    fixes();
    let slab = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 5.0]).unwrap();
    let wall = make_box([10.0, 0.0, 5.0], [10.0, 20.0, 5.0]).unwrap();
    let step = boolean(slab, wall, BooleanOp::Union).unwrap().unwrap();
    let cutter = make_box([0.0, -30.0, -30.0], [30.0, 60.0, 60.0]).unwrap();
    let s2 = 2.0_f64.sqrt();
    let s3 = 3.0_f64.sqrt();
    let s6 = 6.0_f64.sqrt();
    let matrix = if mirrored {
        [
            [-1.0 / s3, 1.0 / s3, -1.0 / s3, 0.0],
            [1.0 / s2, 1.0 / s2, 0.0, 0.0],
            [1.0 / s6, -1.0 / s6, -2.0 / s6, 0.0],
            [10.0, 20.0, 5.0, 1.0],
        ]
    } else {
        [
            [-1.0 / s3, -1.0 / s3, -1.0 / s3, 0.0],
            [1.0 / s2, -1.0 / s2, 0.0, 0.0],
            [-1.0 / s6, -1.0 / s6, 2.0 / s6, 0.0],
            [10.0, 0.0, 5.0, 1.0],
        ]
    };
    cutter.transform(&matrix).unwrap();
    boolean(step, cutter, BooleanOp::Subtract).unwrap().unwrap()
}

/// #22188: a 1.5 x 45-degree chamfer (and equal chamfer and 1.5 round) on a vertical edge meeting
/// a four-edge vertex on a recess floor where one side edge is concave (on the recess floor) and
/// the other is convex (same convexity as the blended edge). Tested in both orientations so both
/// `same = [true, false]` and `same = [false, true]` are exercised. Before the fix, `finish_nx1_end`
/// picked the same-convexity side (whose face is the fillet's own side face) and ran the early gap
/// check on an unprocessed extended vertex, failing with status 1001.
#[test]
fn a_chamfer_on_an_edge_meeting_a_four_edge_recess_floor_vertex_builds() {
    use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
    // Half-space x + y + z < 15 (or its mirror x - y + z < -5) touches the upper wall only at V
    // and removes integral_0^5 (15 - z)^2 / 2 dz = (15^3 - 10^3) / 6 = 2375 / 6 from the slab.
    let expected_input = 3000.0 - 2375.0 / 6.0;
    for mirrored in [false, true] {
        let edge_y = if mirrored { 20.0 } else { 0.0 };
        for case in 0..3 {
            let b = four_edge_recess_floor_vertex(mirrored);
            let before = b.volume(1e-9).unwrap();
            assert!(
                (before - expected_input).abs() < 1e-6,
                "mirrored {mirrored}: input volume {before} vs {expected_input}"
            );
            let e = edge_at(&b, [10.0, edge_y, 7.5]);
            let removed = match case {
                0 => {
                    blend(&b, Blend::Chamfer, &[e], &[1.5], &[], Corners::Filled)
                        .unwrap_or_else(|err| panic!("mirrored {mirrored} equal: {err:?}"));
                    5.0 * 0.5 * 1.5 * 1.5
                }
                1 => {
                    chamfer_sides_facing(
                        &b,
                        &[e],
                        1.5,
                        ChamferSecond::Angle(PI / 4.0),
                        [-1.0, 0.0, 0.0],
                    )
                    .unwrap_or_else(|err| panic!("mirrored {mirrored} 1.5x45: {err:?}"));
                    5.0 * 0.5 * 1.5 * 1.5
                }
                _ => {
                    blend(&b, Blend::Round, &[e], &[1.5], &[], Corners::Filled)
                        .unwrap_or_else(|err| panic!("mirrored {mirrored} round: {err:?}"));
                    5.0 * 1.5 * 1.5 * (1.0 - PI / 4.0)
                }
            };
            let report = b.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "mirrored {mirrored} case {case}: {report}"
            );
            let after = b.volume(1e-9).unwrap();
            let expected = before - removed;
            assert!(
                (after - expected).abs() < 1e-6,
                "mirrored {mirrored} case {case}: volume {after}, expected {expected}"
            );
        }
    }
}

/// The box's edge y = -20, z = 30 of `input` rounded `r` on the side `side` of the boss (-1 its
/// left, x < 0; 1 its mirror), with the corpus's fix set (`corpus`) or none: built, valid at the
/// full check, `topology` (faces, edges, vertices) and the input's shells, the round one face on
/// its exact class, the cylinder of radius r along x about (-20 + r, 30 - r), its rails the
/// lines along x through (x, -20 + r, 30) and (x, -20, 30 - r), the cap edge on the side through
/// x = `side` `side_x`, z = (30 - r + 28) / 2, and the volume the input's less `removed`.
fn assert_round_into_boss_builds(
    input: fn() -> Body,
    side_x: f64,
    removed: f64,
    topology: (usize, usize, usize),
    (r, corpus, side): (f64, bool, f64),
) {
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore::surface::surface::SurfaceKind;
    let what = format!("r {r} corpus {corpus} side {side}");
    let b = input();
    let before = b.volume(1e-9).unwrap();
    let shells = common::kernel_copy(&b).1.shells().len();
    let e = edge_at(&b, [30.0 * side, -20.0, 30.0]);
    if !corpus {
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    }
    let result = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
    fixes();
    result.unwrap_or_else(|err| panic!("{what}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    let (k, brep) = common::kernel_copy(&b);
    let counts = (
        brep.face_list().len(),
        brep.edge_list().len(),
        brep.vertex_list().len(),
    );
    assert_eq!(counts, topology, "{what}: faces, edges, vertices");
    assert_eq!(brep.shells().len(), shells, "{what}: shells");
    // the round's face is its exact class: the cylinder of radius r along x about
    // (-20 + r, 30 - r)
    let rounds = brep
        .face_list()
        .iter()
        .filter(|&&f| {
            let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
            match surface.kind() {
                SurfaceKind::Cone(c) if c.is_cylinder() && (c.bot_radius() - r).abs() < 1e-9 => {
                    let place = c.rev().position();
                    let (o, a) = (place.origin(), place.z_axis());
                    det::hypot(o.y - (-20.0 + r), o.z - (30.0 - r)) < 1e-9
                        && det::hypot(a.y, a.z) < 1e-9 * a.length()
                }
                _ => false,
            }
        })
        .count();
    assert_eq!(rounds, 1, "{what}: the round's cylinder");
    let on_edge = |p: [f64; 3]| {
        let q = solidcore::Vec3::new(p[0], p[1], p[2]);
        brep.edge_list().iter().any(|&e| {
            edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                < 1e-7
        })
    };
    for along in [35.0, 20.0, 10.0] {
        let x = along * side;
        for p in [[x, -20.0 + r, 30.0], [x, -20.0, 30.0 - r]] {
            assert!(on_edge(p), "{what}: no rail through {p:?}");
        }
    }
    let z = (30.0 - r + 28.0) / 2.0;
    assert!(
        on_edge([side_x * side, -20.0, z]),
        "{what}: no cap edge through z {z}"
    );
    let after = b.volume(1e-9).unwrap();
    let expected = before - removed;
    assert!(
        (after - expected).abs() < 1e-6,
        "{what}: volume {after}, expected {expected}"
    );
}

/// Edge 28 of `b27` rounded past the R3 round's own radius (3.5 and 4): the ball does not fit
/// the R3 round, and the irregular-ball refusal used to name 2.99 (the round's radius less the
/// fit margin), at which every ball on the edge's faces still lies past the End on x = 0 (2.99
/// is refused there). The refusal now names the smaller of the two, the past-an-end cutoff
/// less the fit margin, and that size builds: a valid solid, smaller than the input, its rails
/// on the faces it rolls on.
#[test]
fn an_irregular_ball_refusal_names_the_past_an_end_size_when_that_is_smaller() {
    let want = b27_edge_28_cutoff() - B27_FIT_MARGIN;
    // the irregular ball's own size: the R3 round's radius less the fit margin
    let irregular = 3.0 - B27_FIT_MARGIN;
    let mut named = Vec::new();
    for r in [3.5, 4.0] {
        match b27_edge_28(r) {
            Err(Error::TooLarge { size, why, .. }) => {
                assert_eq!(why, Some(RoomReason::BallDoesNotFit), "r {r}");
                assert!((size - want).abs() <= 1e-9, "r {r}: {size} against {want}");
                assert!(size < irregular, "r {r}: {size} not below {irregular}");
                named.push(size);
            }
            Err(e) => panic!("r {r}: {e:?}"),
            Ok(_) => panic!("r {r}: built"),
        }
    }
    let (input, _) = b27();
    let before = input.volume(1e-9).unwrap();
    let size = named[0];
    let made = b27_edge_28(size).unwrap_or_else(|e| panic!("r {size}: {e:?}"));
    assert!(made.check(CheckLevel::All).unwrap().is_valid(), "r {size}");
    let after = made.volume(1e-9).unwrap();
    assert!(
        after > 0.0 && after < before,
        "r {size}: {after} of {before}"
    );
    assert_b27_rails_on_faces(&input, &made, size, 1e-5);
}

/// The plane of the oblique end cut in [`obliquely_cut_bar`]: `2x + y - 2z = -12`, its unit
/// normal (2, 1, -2) / 3 pointing out of the bar.
const CUT: ([f64; 3], f64) = ([2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0], -4.0);

/// A bar x in [0, 6], z in [0, 7.5] along y from -30, its rim x = 0, z = 7.5 rounded R3 (the
/// cylinder about x = 3, z = 4.5 along y, between its tangent edges x = 0, z = 4.5 and x = 3,
/// z = 7.5), its end cut off by the plane [`CUT`] (the half-space beyond removed). The cut
/// meets the R3 round in an ellipse arc from (0, -3, 4.5) to (3, -3, 7.5) that bends back on
/// itself: it reaches y = -0.515 at 135 degrees about the axis.
fn obliquely_cut_bar() -> Body {
    use solidcore_ops::affine::{rotation, then, translation};
    fixes();
    let bar = make_box([0.0, -30.0, 0.0], [6.0, 40.0, 7.5]).unwrap();
    let rim = edge_at(&bar, [0.0, 0.0, 7.5]);
    blend(&bar, Blend::Round, &[rim], &[3.0], &[], Corners::Filled).unwrap();
    // a box whose face y = 0 turns onto the cut's plane: (0, 1, 0) onto the normal n about
    // (0, 1, 0) x n, then out along n to the plane
    let (n, d) = CUT;
    let cutter = make_box([-60.0, 0.0, -60.0], [120.0, 120.0, 120.0]).unwrap();
    let turn = rotation([0.0; 3], [n[2], 0.0, -n[0]], det::acos(n[1])).unwrap();
    let out = translation([n[0] * d, n[1] * d, n[2] * d]).unwrap();
    cutter.transform(&then(&turn, &out).unwrap()).unwrap();
    boolean(bar, cutter, BooleanOp::Subtract).unwrap().unwrap()
}

/// The index of the edge of `b` passing within 1e-6 of `p`.
fn edge_through(b: &Body, p: [f64; 3]) -> usize {
    use solidcore::query::api_queries::{edge_closest_point, get_edges};
    let (k, brep) = common::kernel_copy(b);
    let q = solidcore::math::Vec3::new(p[0], p[1], p[2]);
    get_edges(&brep)
        .unwrap()
        .iter()
        .position(|&e| {
            edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                <= 1e-6
        })
        .unwrap()
}

/// The ball of radius r touching the R3 round of [`obliquely_cut_bar`] at angle t about its
/// axis and the cut's plane from inside the bar: its centre lies on the radial line at 3 - r
/// from the axis, and r inside the plane, `n . c = d - r`.
fn cut_bar_ball(r: f64, t: f64) -> [f64; 3] {
    let (n, d) = CUT;
    let (x, z) = (3.0 + (3.0 - r) * det::cos(t), 4.5 + (3.0 - r) * det::sin(t));
    [x, (d - r - n[0] * x - n[2] * z) / n[1], z]
}

/// The crease's End planes, in closed form: at its end V on x = 0 (t = 180 degrees) and its
/// end W on z = 7.5 (t = 90), each through the end, square to the crease there, signed
/// positive into the edge's span. The crease is (3 + 3 cos t, y(t), 4.5 + 3 sin t) with
/// y(t) = -12 - 2 x + 2 z; into the span from V it runs as t falls, from W as t rises.
fn cut_bar_end_distances(c: [f64; 3]) -> [f64; 2] {
    let point = |t: f64| {
        let (x, z) = (3.0 + 3.0 * det::cos(t), 4.5 + 3.0 * det::sin(t));
        [x, -12.0 - 2.0 * x + 2.0 * z, z]
    };
    // d/dt of the crease: (-3 sin t, 6 sin t + 6 cos t, 3 cos t)
    let into = |t: f64, sense: f64| {
        let v = [
            -3.0 * det::sin(t),
            6.0 * det::sin(t) + 6.0 * det::cos(t),
            3.0 * det::cos(t),
        ];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [sense * v[0] / l, sense * v[1] / l, sense * v[2] / l]
    };
    let signed = |t: f64, sense: f64| {
        let (p, u) = (point(t), into(t, sense));
        (c[0] - p[0]) * u[0] + (c[1] - p[1]) * u[1] + (c[2] - p[2]) * u[2]
    };
    [signed(PI, -1.0), signed(PI / 2.0, 1.0)]
}

/// The round of the oblique cut's crease on the R3 round at r 0.3 and 0.4 (#16156). The balls
/// touching the R3 round along its two tangent edges both lie past the End plane at V, by
/// more than 0.1 (closed form), as the past-an-end refusal's first test asks; but the crease
/// bends back on itself, and the ball touching the round at 135 degrees lies on the span's
/// side of both End planes, by more than 0.9: the round has sections between the edge's
/// ends. The refusal used to judge from the two tangent edges' balls alone, assuming the
/// balls between them lie no nearer the span, and refused it (`EndRollsIntoSmoothEnd`). It
/// now refuses only where every ball on the R3 round is proven past the plane, which this is
/// not: the round builds, a valid solid smaller than the bar.
#[test]
fn a_round_whose_balls_bend_back_between_the_ends_is_not_refused_past_an_end() {
    let input = obliquely_cut_bar();
    assert!(input.check(CheckLevel::All).unwrap().is_valid());
    let before = input.volume(1e-9).unwrap();
    let t = 3.0 * PI / 4.0;
    let (x, z) = (3.0 + 3.0 * det::cos(t), 4.5 + 3.0 * det::sin(t));
    let crease = [x, -12.0 - 2.0 * x + 2.0 * z, z];
    for r in [0.3, 0.4] {
        // the premise, in closed form
        let [at_v, _] = cut_bar_end_distances(cut_bar_ball(r, PI));
        let [far_v, _] = cut_bar_end_distances(cut_bar_ball(r, PI / 2.0));
        assert!(at_v < -0.1 && far_v < -0.1, "r {r}: {at_v}, {far_v}");
        let [mid_v, mid_w] = cut_bar_end_distances(cut_bar_ball(r, t));
        assert!(mid_v > 0.9 && mid_w > 0.9, "r {r}: {mid_v}, {mid_w}");
        let body = input.copy().unwrap();
        let e = edge_through(&body, crease);
        match blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Ok(_) => {
                assert!(body.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
                let after = body.volume(1e-9).unwrap();
                assert!(after > 0.0 && after < before, "r {r}: {after} of {before}");
            }
            Err(e) => panic!("r {r}: {e:?}"),
        }
    }
}

/// Where the two lobes of [`two_lobes`] start their circles, as SolidCraft's `solid.cylinder`
/// does (`SEAM_ANGLE`, radians from the x axis).
const LOBE_SEAM: f64 = 0.6131;

/// The lobes' centres and radii: ø82 at (40, 0) and ø60 at (-20, 15).
const LOBES: [([f64; 2], f64); 2] = [([40.0, 0.0], 41.0), ([-20.0, 15.0], 30.0)];

/// The lobes' height.
const LOBE_HEIGHT: f64 = 15.0;

/// SolidCraft #17345's figure-8 boss: the two cylinders of [`LOBES`], each a circle starting at
/// [`LOBE_SEAM`] swept 15 along z, joined.
fn two_lobes() -> Body {
    lobes_seamed([LOBE_SEAM.to_degrees(); 2])
}

/// The cylinder of radius `r` about `(cx, cy)` from `z0` to `z1`, its circle starting at
/// `seam_deg` (degrees about its axis).
fn seamed_cylinder(([cx, cy], r): ([f64; 2], f64), seam_deg: f64, z0: f64, z1: f64) -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::create_arc;
    use solidcore::sweep::api_brep::create_linear_sweep;
    common::built(|k| {
        let circle = KCurve::from(create_arc(
            Point3::new(cx, cy, z0),
            r,
            seam_deg - 360.0,
            seam_deg,
        )?);
        create_linear_sweep(
            k,
            &[Some(&circle)],
            solidcore::Vec3::new(0.0, 0.0, 1.0),
            z1 - z0,
            true,
        )
    })
}

/// The cylinders of [`LOBES`], each a circle starting at `seams_deg` (degrees about its axis)
/// swept 15 along z, joined.
fn lobes_seamed(seams_deg: [f64; 2]) -> Body {
    boolean(
        seamed_cylinder(LOBES[0], seams_deg[0], 0.0, LOBE_HEIGHT),
        seamed_cylinder(LOBES[1], seams_deg[1], 0.0, LOBE_HEIGHT),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap()
}

/// The point where the lobes' circles cross on the side the round of #17345 is on (above the
/// line through the centres, (8.036, 25.677)).
fn lobe_crossing() -> (f64, f64) {
    let p = circles_cross(LOBES[0], LOBES[1]);
    assert!(
        (p.0 - 8.03584).abs() < 1e-4 && (p.1 - 25.67669).abs() < 1e-4,
        "{p:?}"
    );
    p
}

/// The point where the circles `a` and `b` cross to the right of the line from `a`'s centre to
/// `b`'s (looking along it from `a`), in closed form.
fn circles_cross(a: ([f64; 2], f64), b: ([f64; 2], f64)) -> (f64, f64) {
    let ([ax, ay], ra) = a;
    let ([bx, by], rb) = b;
    let (dx, dy) = (bx - ax, by - ay);
    let d = (dx * dx + dy * dy).sqrt();
    let along = (d * d + ra * ra - rb * rb) / (2.0 * d);
    let h = (ra * ra - along * along).sqrt();
    let (ux, uy) = (dx / d, dy / d);
    (ax + ux * along + uy * h, ay + uy * along - ux * h)
}

/// The ball of radius `r` of the round at [`lobe_crossing`]: its centre, outside both lobes and
/// touching each (`r1 + r` from the first centre, `r2 + r` from the second).
fn lobe_ball(r: f64) -> (f64, f64) {
    let ([ax, ay], ra) = LOBES[0];
    let ([bx, by], rb) = LOBES[1];
    circles_cross(([ax, ay], ra + r), ([bx, by], rb + r))
}

/// The area the round `r` adds to the lobes' section: the region bounded by the first lobe's
/// circle from the crossing to the ball's contact, the ball from there to its contact on the
/// second lobe, and the second lobe's circle back to the crossing, by Green's theorem over its
/// three arcs (each the shorter way round).
fn lobe_round_area(r: f64) -> f64 {
    let p = lobe_crossing();
    let c = lobe_ball(r);
    let [([ax, ay], ra), ([bx, by], rb)] = LOBES;
    let angle = |cx: f64, cy: f64, q: (f64, f64)| det::atan2(q.1 - cy, q.0 - cx);
    let short = |from: f64, to: f64| {
        let mut d = to - from;
        while d > PI {
            d -= 2.0 * PI;
        }
        while d < -PI {
            d += 2.0 * PI;
        }
        from + d
    };
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    // the contacts: on each lobe's circle towards the ball's centre
    let toward = |cx: f64, cy: f64, rad: f64| {
        let (dx, dy) = (c.0 - cx, c.1 - cy);
        let l = (dx * dx + dy * dy).sqrt();
        (cx + rad * dx / l, cy + rad * dy / l)
    };
    let t1 = toward(ax, ay, ra);
    let t2 = toward(bx, by, rb);
    let (p1, q1) = (angle(ax, ay, p), angle(ax, ay, t1));
    let (s1, s2) = (angle(c.0, c.1, t1), angle(c.0, c.1, t2));
    let (q2, p2) = (angle(bx, by, t2), angle(bx, by, p));
    let total = arc(ax, ay, ra, p1, short(p1, q1))
        + arc(c.0, c.1, r, s1, short(s1, s2))
        + arc(bx, by, rb, q2, short(q2, p2));
    total.abs()
}

/// The lobes' section area: both discs less their lens, in closed form.
fn lobes_area() -> f64 {
    let [([ax, ay], ra), ([bx, by], rb)] = LOBES;
    let d = (det::powi(bx - ax, 2) + det::powi(by - ay, 2)).sqrt();
    let lens = ra * ra * det::acos((d * d + ra * ra - rb * rb) / (2.0 * d * ra))
        + rb * rb * det::acos((d * d + rb * rb - ra * ra) / (2.0 * d * rb))
        - 0.5 * ((-d + ra + rb) * (d + ra - rb) * (d - ra + rb) * (d + ra + rb)).sqrt();
    PI * (ra * ra + rb * rb) - lens
}

#[test]
fn the_lobe_round_area_oracle_agrees_with_the_triangle_less_its_sectors() {
    // a second closed form: the triangle of the three centres less the three sectors at its
    // corners, plus the half of the lens on the ball's side (counted in both lobes' sectors)
    let [([ax, ay], ra), ([bx, by], rb)] = LOBES;
    let d = (det::powi(bx - ax, 2) + det::powi(by - ay, 2)).sqrt();
    let lens = PI * (ra * ra + rb * rb) - lobes_area();
    // the R10 ball #17345 names
    let (cx, cy) = lobe_ball(10.0);
    assert!(
        (cx - 10.115).abs() < 1e-3 && (cy - 41.327).abs() < 1e-3,
        "({cx}, {cy})"
    );
    for r in [2.0, 5.0, 6.02, 6.03, 10.0, 14.0] {
        let (cx, cy) = lobe_ball(r);
        let (e, f) = (ra + r, rb + r);
        assert!((det::hypot(cx - ax, cy - ay) - e).abs() < 1e-12);
        assert!((det::hypot(cx - bx, cy - by) - f).abs() < 1e-12);
        let triangle = 0.5 * ((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)).abs();
        let corner = |opposite: f64, s: f64, t: f64| {
            det::acos((s * s + t * t - opposite * opposite) / (2.0 * s * t))
        };
        let (alpha, beta, gamma) = (corner(f, d, e), corner(e, d, f), corner(d, e, f));
        let sectors = 0.5 * (ra * ra * alpha + rb * rb * beta + r * r * gamma);
        let expected = triangle - sectors + 0.5 * lens;
        let got = lobe_round_area(r);
        assert!(
            (got - expected).abs() < 1e-9 * expected.max(1.0),
            "r {r}: {got} vs {expected}"
        );
    }
}

/// The angle about the second lobe's axis, in degrees within [0, 360), where the ball of radius
/// `r` touches it.
fn second_lobe_contact_deg(r: f64) -> f64 {
    let (cx, cy) = lobe_ball(r);
    let ([bx, by], _) = LOBES[1];
    det::atan2(cy - by, cx - bx).to_degrees().rem_euclid(360.0)
}

/// The radius at which the ball's contact on the second lobe reaches its seam: there the
/// contact angle is [`LOBE_SEAM`], by bisection on the closed form (the angle grows with `r`).
fn seam_reach() -> f64 {
    let seam = LOBE_SEAM.to_degrees();
    let (mut lo, mut hi) = (1.0_f64, 10.0_f64);
    assert!(second_lobe_contact_deg(lo) < seam && second_lobe_contact_deg(hi) > seam);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if second_lobe_contact_deg(mid) < seam {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// SolidCraft #17345 (#15767): a lone round along the straight edge where two joined cylinders
/// meet, the ø60 lobe's seam (35.13 deg about its axis) a little past the edge on that lobe's
/// wall. Past r = 6.0024 (the closed form's `seam_reach`) the ball's contact on that wall lies
/// past the seam all along the edge: the face beside the round is the sliver between the edge
/// and the seam, and the ball rolls over the seam onto the rest of the wall. On main the round
/// was refused as larger than its faces, naming 5.992, at every radius past it. Each radius,
/// below the seam's reach and above it (the ball solved past the seam stopped between 6.02 and
/// 6.03 on the closed surface's domain end), builds, checks valid at every level, and has the
/// closed-form volume: the lobes' section plus the round's area, times the height. The round's
/// rails lie at the ball's contacts.
///
/// Also every radius from 6.001 to 6.015 in steps of 0.001, and 6.025 to 6.04: just past the
/// reach the rail on the ø60 wall lies 0.0005 to 0.03 past the seam, and the round's cap edges
/// run along the body's cap edge between the seam's vertex and the rail's for that short
/// length. That run was dropped as a tangent touch, being under a twentieth of the cap edge, and
/// the piece then classified by a point test on the cap's boundary: by rounding outside the
/// cap, when the trim collected the whole body and was refused as leaking ("the faces the rails
/// enclose reach past the rails"; 12 to 22 of the radii 5.980 to 6.040, both modes, depending on
/// rounding). Past the reach the round takes the seam's edge with the sliver: no edge runs through
/// the seam's line, and the body has 6 faces (each lobe's wall in two, less the sliver, the round
/// and the caps); below it, the seam's edge stays and the sliver's remainder makes 7.
#[test]
fn a_lone_round_between_two_cylinders_rolls_over_the_seam_of_one() {
    use solidcore::query::api_queries::edge_closest_point;
    let reach = seam_reach();
    assert!((reach - 6.0024).abs() < 1e-4, "seam reach {reach}");
    let band = (1..=15).map(|i| 6.0 + 0.001 * f64::from(i));
    let radii: Vec<f64> = [2.0, 5.0, 5.99, 6.0, 6.01, 6.02, 6.03, 6.1, 8.0, 10.0, 14.0]
        .into_iter()
        .chain(band)
        .chain([6.025, 6.035, 6.04])
        .collect();
    let seam = on_second_lobe(LOBE_SEAM.to_degrees());
    for corpus in [true, false] {
        if corpus {
            fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for &r in &radii {
            let b = two_lobes();
            let (px, py) = lobe_crossing();
            let e = edge_at(&b, [px, py, LOBE_HEIGHT / 2.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("corpus {corpus} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "corpus {corpus} r {r}: {report}");
            let v = b.volume(1e-9).unwrap();
            let expected = LOBE_HEIGHT * (lobes_area() + lobe_round_area(r));
            assert!(
                (v - expected).abs() < 1e-6,
                "corpus {corpus} r {r}: volume {v}, expected {expected}"
            );
            // a rail through each contact, at three heights
            let (cx, cy) = lobe_ball(r);
            let (k, brep) = common::kernel_copy(&b);
            for ([lx, ly], lr) in LOBES {
                let (dx, dy) = (cx - lx, cy - ly);
                let l = det::hypot(dx, dy);
                let (tx, ty) = (lx + lr * dx / l, ly + lr * dy / l);
                for z in [0.5, 7.5, 14.5] {
                    let q = solidcore::Vec3::new(tx, ty, z);
                    let on_edge = brep.edge_list().iter().any(|&e| {
                        edge_closest_point(&k, &brep, e, q)
                            .unwrap()
                            .closest
                            .distance
                            < 1e-7
                    });
                    assert!(
                        on_edge,
                        "corpus {corpus} r {r}: no rail through ({tx}, {ty}, {z})"
                    );
                }
            }
            // the seam's edge, kept below the reach and taken by the round past it
            let q = solidcore::Vec3::new(seam.0, seam.1, 7.5);
            let seam_edge = brep.edge_list().iter().any(|&e| {
                edge_closest_point(&k, &brep, e, q)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-7
            });
            assert_eq!(seam_edge, r < reach, "corpus {corpus} r {r}: seam edge");
            let faces = if r < reach { 7 } else { 6 };
            assert_eq!(brep.face_list().len(), faces, "corpus {corpus} r {r}");
        }
    }
}

/// The point at `deg` degrees about the second lobe's axis, on its wall.
fn on_second_lobe(deg: f64) -> (f64, f64) {
    let ([bx, by], rb) = LOBES[1];
    let a = deg.to_radians();
    (bx + rb * det::cos(a), by + rb * det::sin(a))
}

/// A sharp edge where the seam was (#17345's lobes, a real defect next to the seam's
/// rollover): the ø60 lobe seamed at 200 deg, away from the round, and its wall cut flat along
/// the chord from 35.13 deg (where its seam was) to 95 deg about its axis. The round's face on
/// that wall is again the sliver from the edge to 35.13 deg, now ending in a sharp edge on the
/// flat (the chord turns 30 deg from the wall). Below the radius at which the ball's contact on
/// the wall reaches that edge, the round builds with the lobes' closed-form volume less the cut
/// segment. Past it the ball rolls on the sharp edge itself (#24403's edge contact) and the round
/// ends on the caps, where that edge ends (#24374; it was refused there, naming the radius less
/// 1e-5): it builds, checks valid at every level, and has the lobes' volume less the segment plus
/// the round's area against the edge ([`lobe_edge_round_area`]), times the height; the sliver is
/// gone, its middle inside the part.
#[test]
fn a_lone_round_between_two_cylinders_rolls_onto_a_sharp_edge_and_ends_on_the_caps() {
    fixes();
    let (a1, a2) = (LOBE_SEAM.to_degrees(), 95.0_f64);
    let (p1, p2) = (on_second_lobe(a1), on_second_lobe(a2));
    // the cutter: the region beyond the chord, swept through the lobes' height
    let mid = 0.5 * (a1 + a2);
    let out = (
        det::cos(mid.to_radians()) * 30.0,
        det::sin(mid.to_radians()) * 30.0,
    );
    let quad = [
        p1,
        p2,
        (p2.0 + out.0, p2.1 + out.1),
        (p1.0 + out.0, p1.1 + out.1),
    ];
    let cutter = common::built(|k| {
        use solidcore::curve::curve::Curve as KCurve;
        use solidcore::math::Point3;
        use solidcore::primitive::api_curves::create_line_segment;
        use solidcore::sweep::api_brep::create_linear_sweep;
        let sides: Vec<KCurve> = (0..4)
            .map(|i| {
                let (a, b) = (quad[i], quad[(i + 1) % 4]);
                KCurve::from(
                    create_line_segment(Point3::new(a.0, a.1, -1.0), Point3::new(b.0, b.1, -1.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&KCurve>> = sides.iter().map(Some).collect();
        create_linear_sweep(
            k,
            &refs,
            solidcore::Vec3::new(0.0, 0.0, 1.0),
            LOBE_HEIGHT + 2.0,
            true,
        )
    });
    let input = boolean(
        lobes_seamed([LOBE_SEAM.to_degrees(), 200.0]),
        cutter,
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    assert!(input.check(CheckLevel::All).unwrap().is_valid());
    // the segment the chord cuts off the ø60 disc
    let theta = (a2 - a1).to_radians();
    let segment = 0.5 * 30.0 * 30.0 * (theta - det::sin(theta));
    let reach = seam_reach();
    let (px, py) = lobe_crossing();
    for r in [5.0, 5.99] {
        assert!(r < reach);
        let b = input.copy().unwrap();
        let e = edge_at(&b, [px, py, LOBE_HEIGHT / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let v = b.volume(1e-9).unwrap();
        let expected = LOBE_HEIGHT * (lobes_area() - segment + lobe_round_area(r));
        assert!(
            (v - expected).abs() < 1e-6,
            "r {r}: volume {v}, expected {expected}"
        );
    }
    // the sliver's middle, on the ø60 wall between the crossing and the sharp edge, at half
    // height: on the sliver before the round
    let ([bx, by], _) = LOBES[1];
    let from = det::atan2(py - by, px - bx).to_degrees();
    let mid = on_second_lobe(0.5 * (from + a1));
    let mid = (mid.0, mid.1, LOBE_HEIGHT / 2.0);
    assert!(on_a_face(&input, mid), "the sliver's middle {mid:?}");
    for (r, closed) in [
        (6.1, 117420.80757632275),
        (8.0, 117491.86538406747),
        (10.0, 117544.58102066883),
    ] {
        assert!(r > reach);
        let b = input.copy().unwrap();
        let e = edge_at(&b, [px, py, LOBE_HEIGHT / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let expected = LOBE_HEIGHT * (lobes_area() - segment + lobe_edge_round_area(r, p1));
        assert!(
            (expected - closed).abs() < 1e-6,
            "r {r}: closed form {expected}"
        );
        let v = b.volume(1e-9).unwrap();
        assert!(
            (v - expected).abs() < 1e-6,
            "r {r}: volume {v}, expected {expected}"
        );
        assert!(!on_a_face(&b, mid), "r {r}: the sliver is left");
    }
}

/// SolidCraft #41577: a radius-3 boss on a block's side, beside a slot, its seam 0.1 round from
/// its foot, which leaves a sliver of the boss's wall between the foot and the seam. The round at
/// the foot is wider than the flat strip to the slot, so its ball rolls over the seam up the boss
/// on one side and rests on the slot's sharp rim on the other. It went on over the rim and left a
/// ridge above the slot (block), or was refused (drum: a radius-16 cylinder with a round pocket,
/// the ball 6.3 degrees past the drum's face). The part with the boss's seam away from the foot
/// always built right. Both have the volume of the section bounded by the boss, the face and the
/// ball that touches the boss and the rim ([`foot_round_on_rim_area`]), times the height.
#[test]
fn a_boss_foot_beside_its_seam_and_a_slot_rests_on_the_slot_s_rim() {
    fixes();
    let height = 10.0;
    let cut = |a, b| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let check =
        |name: &str, seams: &[f64], side: &Body, boss: ([f64; 2], f64), rim: (f64, f64), r: f64| {
            let ([cx, cy], rb) = boss;
            for &seam in seams {
                let what = format!("{name}, r {r}, seam at {seam}");
                let boss = seamed_cylinder(boss, seam, 0.0, height);
                let b = boolean(side.copy().unwrap(), boss, BooleanOp::Union)
                    .unwrap()
                    .unwrap();
                let (foot, bulge) = if name == "block" {
                    ((cx + (rb * rb - cy * cy).sqrt(), 0.0), None)
                } else {
                    (circles_cross(([0.0; 2], 16.0), ([cx, cy], rb)), Some(16.0))
                };
                let v0 = b.volume(1e-9).unwrap();
                let e = edge_at(&b, [foot.0, foot.1, height / 2.0]);
                blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                    .unwrap_or_else(|err| panic!("{what}: {err:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{what}: {report}");
                let added = b.volume(1e-9).unwrap() - v0;
                let want = height * foot_round_on_rim_area(([cx, cy], rb), foot, rim, bulge, r);
                assert!(
                    (added - want).abs() < 1e-6,
                    "{what}: adds {added}, not {want}"
                );
            }
        };
    let all = [0.0, 90.0, 180.0, 270.0];
    let block = make_box([-20.0, -20.0, 0.0], [40.0, 20.0, height]).unwrap();
    for (strip, r) in [(1.0, 2.0), (0.3, 1.0), (1.5, 3.0)] {
        let slot = make_box([3.0 + strip, -5.0, -1.0], [4.0, 6.0, height + 2.0]).unwrap();
        let side = cut(block.copy().unwrap(), slot);
        check(
            "block",
            &all,
            &side,
            ([0.0, 0.1], 3.0),
            (3.0 + strip, 0.0),
            r,
        );
    }
    // a block twice as tall as the boss and the slot: its side runs on above both to the far
    // corner, sharp or rounded. Rounded, the side has a smooth far edge as well as the rim. Only
    // with the seam beside the foot: elsewhere this round is refused
    for rounded in [false, true] {
        let block = make_box([-20.0, -20.0, 0.0], [40.0, 20.0, 2.0 * height]).unwrap();
        if rounded {
            let corner = edge_at(&block, [20.0, 0.0, height]);
            blend(
                &block,
                Blend::Round,
                &[corner],
                &[3.0],
                &[],
                Corners::Filled,
            )
            .unwrap();
        }
        let slot = make_box([4.0, -5.0, -1.0], [4.0, 6.0, height + 2.0]).unwrap();
        let side = cut(block, slot);
        check("block", &[0.0], &side, ([0.0, 0.1], 3.0), (4.0, 0.0), 2.0);
    }
    let pocket = ([7.0, 15.0], 3.0);
    let side = cut(
        seamed_cylinder(([0.0; 2], 16.0), 270.0, 0.0, height),
        seamed_cylinder(pocket, 90.0, -1.0, height + 1.0),
    );
    let rim = circles_cross(pocket, ([0.0; 2], 16.0));
    check("drum", &all, &side, ([0.0, 15.8], 3.0), rim, 2.0);
}

/// SolidCraft #43460: a boss's foot beside a slot or a block's end, rounded wider than the flat
/// strip between them, must come out the same wherever the boss's seam lies — including right at
/// the foot, just past the foot when the ball's contact lies more than a tenth of a turn past the
/// seam, just past the strip's width (under half a degree past the flat), and when the initial
/// surface foot falls just before the periodic seam so the global solve also returns a clamped
/// seam minimum.
#[test]
fn a_boss_foot_beside_a_slot_or_end_keeps_its_shape_with_its_seam_near_the_foot() {
    fixes();
    let height = 14.443;
    let block = make_box(
        [-19.821, -12.513, 0.0],
        [38.965_877_911_211_18, 12.513, height],
    )
    .unwrap();
    let slot = make_box(
        [3.956_877_911_211_176_3, -3.253, -1.0],
        [11.188, 8.0, height + 2.0],
    )
    .unwrap();
    let side = boolean(block, slot, BooleanOp::Subtract).unwrap().unwrap();
    let rb: f64 = 2.359;
    let cy: f64 = 0.024;
    let foot = ((rb * rb - cy * cy).sqrt(), 0.0);
    let rim = (3.956_877_911_211_176_3, 0.0);
    let exact_foot_deg = 360.0 + det::atan2(-cy, foot.0).to_degrees();
    let seam_from_issue =
        360.0 + det::atan2(-0.002_941_800_570_947_003_7, 0.999_995_672_895_338_4).to_degrees();

    for (r, seams) in [
        (
            4.154_f64,
            &[
                seam_from_issue,
                exact_foot_deg,
                359.42,
                359.6,
                0.0,
                0.5,
                5.0,
                270.0,
            ][..],
        ),
        (2.125, &[seam_from_issue, exact_foot_deg, 5.0, 270.0]),
        (8.0, &[seam_from_issue, exact_foot_deg, 5.0, 30.0, 270.0]),
    ] {
        let want = height * foot_round_on_rim_area(([0.0, cy], rb), foot, rim, None, r);
        for &seam in seams {
            let what = format!("slot r={r} seam={seam:.4}");
            let boss = seamed_cylinder(([0.0, cy], rb), seam, 0.0, height);
            let b = boolean(side.copy().unwrap(), boss, BooleanOp::Union)
                .unwrap()
                .unwrap();
            let v0 = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [foot.0, foot.1, height / 2.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            let added = b.volume(1e-9).unwrap() - v0;
            assert!(
                (added - want).abs() < 1e-5,
                "{what}: adds {added:.6}, want {want:.6}"
            );
        }
    }

    // Boss beside a block's end (cy = 0, foot at exact 0°) at normal and 10× scale.
    for scale in [1.0_f64, 10.0] {
        let block_end = make_box(
            [-20.0 * scale, -12.0 * scale, 0.0],
            [24.0 * scale, 12.0 * scale, 10.0 * scale],
        )
        .unwrap();
        let rb = 2.5 * scale;
        let r = 4.0 * scale;
        let want = 10.0
            * scale
            * foot_round_on_rim_area(([0.0, 0.0], rb), (rb, 0.0), (4.0 * scale, 0.0), None, r);
        for seam in [0.0, 0.1, 359.9, 270.0] {
            let what = format!("end scale={scale} seam={seam}");
            let boss = seamed_cylinder(([0.0, 0.0], rb), seam, 0.0, 10.0 * scale);
            let b = boolean(block_end.copy().unwrap(), boss, BooleanOp::Union)
                .unwrap()
                .unwrap();
            let v0 = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [rb, 0.0, 5.0 * scale]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            let added = b.volume(1e-9).unwrap() - v0;
            assert!(
                (added - want).abs() < 1e-5 * scale.powi(3),
                "{what}: adds {added:.6}, want {want:.6}"
            );
        }
    }

    // Seam away from the foot (270° and 180°): large fillet radii relative to the boss radius
    // must keep matching the exact closed-form volume on the rim (#45380 review).
    for (label, rb, cy, strip, r, h, seam, beside_end) in [
        (
            "row 1: r=14.3 seam=270",
            5.2_f64,
            2.9_f64,
            0.7_f64,
            14.3_f64,
            10.0_f64,
            270.0_f64,
            false,
        ),
        (
            "row 2: r=3.8 seam=270",
            6.8,
            -3.2,
            1.9,
            3.8,
            10.0,
            270.0,
            false,
        ),
        (
            "row 3: r=52 seam=270",
            21.0,
            9.0,
            2.0,
            52.0,
            100.0,
            270.0,
            false,
        ),
        (
            "row 4: r=135 seam=180 end",
            51.0,
            24.0,
            5.0,
            135.0,
            100.0,
            180.0,
            true,
        ),
        (
            "row 5: r=232 seam=270",
            88.0,
            44.0,
            10.0,
            232.0,
            100.0,
            270.0,
            false,
        ),
    ] {
        let foot_x = (rb * rb - cy * cy).sqrt();
        let rim_x = foot_x + strip;
        let base = if beside_end {
            make_box([-200.0, -140.0, 0.0], [200.0 + rim_x, 140.0, h]).unwrap()
        } else {
            let s = h / 10.0;
            let blk = make_box(
                [-20.0 * s, -14.0 * s, 0.0],
                [20.0 * s + rim_x + 15.0 * s, 14.0 * s, h],
            )
            .unwrap();
            let sl = make_box([rim_x, -3.5 * s, -s], [12.0 * s, 8.0 * s, h + 2.0 * s]).unwrap();
            boolean(blk, sl, BooleanOp::Subtract).unwrap().unwrap()
        };
        let boss = seamed_cylinder(([0.0, cy], rb), seam, 0.0, h);
        let b = boolean(base, boss, BooleanOp::Union).unwrap().unwrap();
        let v0 = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [foot_x, 0.0, h / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{label}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        let added = b.volume(1e-9).unwrap() - v0;
        let want =
            h * foot_round_on_rim_area(([0.0, cy], rb), (foot_x, 0.0), (rim_x, 0.0), None, r);
        assert!(
            (added - want).abs() < 1e-5 * want,
            "{label}: adds {added:.6}, want {want:.6}"
        );
    }
}

/// The area a round `r` adds at the foot `foot` of the boss `boss` where its ball touches the
/// boss and the point `rim`: the region from the foot along the face (a straight line, or the
/// circle of radius `bulge` about the origin) to the rim, the ball's arc to its contact on the
/// boss, and the boss's circle back, by Green's theorem over the arcs (each the shorter way
/// round).
fn foot_round_on_rim_area(
    boss: ([f64; 2], f64),
    foot: (f64, f64),
    rim: (f64, f64),
    bulge: Option<f64>,
    r: f64,
) -> f64 {
    let ([bx, by], rb) = boss;
    // the ball outside the block: of the two through the rim touching the boss, the higher
    let c = [
        circles_cross((boss.0, rb + r), ([rim.0, rim.1], r)),
        circles_cross(([rim.0, rim.1], r), (boss.0, rb + r)),
    ]
    .into_iter()
    .max_by(|a, b| a.1.total_cmp(&b.1))
    .unwrap();
    let l = rb + r;
    let t = (bx + rb * (c.0 - bx) / l, by + rb * (c.1 - by) / l);
    let arc = |(cx, cy): (f64, f64), rad: f64, p: (f64, f64), q: (f64, f64)| {
        let from = det::atan2(p.1 - cy, p.0 - cx);
        let turn = det::atan2(q.1 - cy, q.0 - cx) - from;
        let to = from + turn - 2.0 * PI * (turn / (2.0 * PI)).round();
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    let along_face = match bulge {
        Some(rad) => arc((0.0, 0.0), rad, foot, rim),
        None => 0.5 * (foot.0 * rim.1 - foot.1 * rim.0),
    };
    (along_face + arc(c, r, rim, t) + arc((bx, by), rb, t, foot)).abs()
}

/// The area the round `r` adds to the lobes' section of
/// [`a_lone_round_between_two_cylinders_rolls_onto_a_sharp_edge_and_ends_on_the_caps`], its
/// ball rolling on the sharp edge at `p1` on the second lobe's circle: the ball's centre is
/// `41 + r` from the first lobe's centre and `r` from `p1`, outside the second lobe, and the
/// region is bounded by the first lobe's circle from the crossing to the ball's contact T1, the
/// ball from T1 to `p1`, and the second lobe's circle from `p1` back to the crossing, by Green's
/// theorem over its three arcs (each the shorter way round), as [`lobe_round_area`]. At r 8 the
/// centre is (9.61598, 38.44232) and T1 (14.57664, 32.16602).
fn lobe_edge_round_area(r: f64, p1: (f64, f64)) -> f64 {
    let x = lobe_crossing();
    let [([ax, ay], ra), ([bx, by], rb)] = LOBES;
    // of the two balls through p1 touching the first lobe, the one outside the second
    let c = [
        circles_cross(([ax, ay], ra + r), ([p1.0, p1.1], r)),
        circles_cross(([p1.0, p1.1], r), ([ax, ay], ra + r)),
    ]
    .into_iter()
    .find(|c| det::hypot(c.0 - bx, c.1 - by) > rb)
    .unwrap();
    let angle = |cx: f64, cy: f64, q: (f64, f64)| det::atan2(q.1 - cy, q.0 - cx);
    let short = |from: f64, to: f64| {
        let mut d = to - from;
        while d > PI {
            d -= 2.0 * PI;
        }
        while d < -PI {
            d += 2.0 * PI;
        }
        from + d
    };
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    let l = det::hypot(c.0 - ax, c.1 - ay);
    let t1 = (ax + ra * (c.0 - ax) / l, ay + ra * (c.1 - ay) / l);
    let (q0, q1) = (angle(ax, ay, x), angle(ax, ay, t1));
    let (s1, s2) = (angle(c.0, c.1, t1), angle(c.0, c.1, p1));
    let (u1, u2) = (angle(bx, by, p1), angle(bx, by, x));
    let total = arc(ax, ay, ra, q0, short(q0, q1))
        + arc(c.0, c.1, r, s1, short(s1, s2))
        + arc(bx, by, rb, u1, short(u1, u2));
    total.abs()
}

/// Whether the point `q` lies on a face of `b` (within 1e-7).
fn on_a_face(b: &Body, q: (f64, f64, f64)) -> bool {
    let (k, mut brep) = common::kernel_copy(b);
    let p = solidcore::Vec3::new(q.0, q.1, q.2);
    brep.face_list().to_vec().into_iter().any(|f| {
        solidcore::query::face::p1::point_on_face(&k, &mut brep, f, p, 1e-7)
            .unwrap()
            .is_some()
    })
}

/// #17345's lobes as a pocket: the box [-60, 90] x [-50, 55] x [0, 15] less both cylinders
/// (each run through it, seamed at 35.13 deg about its axis). The edge where the two hole walls
/// cross at (8.036, 25.677) is convex; its round removes the region between the walls and the
/// ball, the same region the boss's round adds (the ball outside both circles, touching each),
/// and past the seam's reach its contact on the ø60 hole wall rolls over that wall's seam. Each
/// radius builds, checks valid at every level, and has the closed-form volume: the box less the
/// lobes' section and the round's area, times the height.
#[test]
fn a_lone_round_between_two_hole_walls_rolls_over_the_seam_of_one() {
    let reach = seam_reach();
    let (px, py) = lobe_crossing();
    let seam = LOBE_SEAM.to_degrees();
    for corpus in [true, false] {
        if corpus {
            fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        let mut input = make_box([-60.0, -50.0, 0.0], [150.0, 105.0, LOBE_HEIGHT]).unwrap();
        for lobe in LOBES {
            let hole = seamed_cylinder(lobe, seam, -1.0, LOBE_HEIGHT + 1.0);
            input = boolean(input, hole, BooleanOp::Subtract).unwrap().unwrap();
        }
        assert!(input.check(CheckLevel::All).unwrap().is_valid());
        // The round removes 15 times its area from whatever the input measures: the input's
        // own measured volume differs from 15 (150 x 105 - lobes) by ~4e-3 (3.5e-8 relative,
        // the boolean's walls), which is not this round's business, so the round is judged on
        // the difference alone. A convex round's surface is fitted to the kernel's
        // approximation tolerance (5e-6), so the removed volume may differ from the exact
        // ball's by at most that times the round's area (under 15 r pi); it measures 2.6e-6 at
        // r 5 and 2.2e-4 at r 10, the same at any volume accuracy, the same on either side of
        // the seam, and bit-identical on main at R5 and at R8, past the seam (built there with
        // the corpus's fixes): it is the fit's, not this change's.
        let before = input.volume(1e-9).unwrap();
        for r in [5.0, 5.99, 6.03, 8.0, 10.0] {
            assert_eq!(r > reach, r > 6.0, "r {r}");
            let b = input.copy().unwrap();
            let e = edge_at(&b, [px, py, LOBE_HEIGHT / 2.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("corpus {corpus} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "corpus {corpus} r {r}: {report}");
            let v = b.volume(1e-9).unwrap();
            let expected = LOBE_HEIGHT * lobe_round_area(r);
            assert!(
                (before - v - expected).abs() < 5e-6 * LOBE_HEIGHT * r * PI,
                "corpus {corpus} r {r}: removed {}, expected {expected}",
                before - v
            );
        }
    }
}

/// The ø60 lobe of #17345 on a slab: the cylinder of radius 30 about (-20, 15), seamed at
/// 35.13 deg, joined to the box [-60, 60] x [-20, 30] x [0, 15], whose top face y = 30 meets
/// the wall at 30 deg about the axis, (5.981, 30). The lone round along that edge, between a
/// plane and a cylinder: its ball, centre (bx, 30 + r) with (bx + 20)^2 + (15 + r)^2 = (30 +
/// r)^2, touches the top at (bx, 30) and the wall towards its centre; past the radius at which
/// that contact reaches the seam, it rolls over it.
fn slab_round(r: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
    let bx = -20.0 + (det::powi(30.0 + r, 2) - det::powi(15.0 + r, 2)).sqrt();
    let centre = (bx, 30.0 + r);
    let (dx, dy) = (bx + 20.0, 15.0 + r);
    let l = det::hypot(dx, dy);
    (
        (bx, 30.0),
        (-20.0 + 30.0 * dx / l, 15.0 + 30.0 * dy / l),
        centre,
    )
}

/// The area the slab's round adds: the region bounded by the top from the edge's point to the
/// ball's contact, the ball to its contact on the wall, and the wall back to the edge's point,
/// by Green's theorem over its line and its two arcs.
fn slab_round_area(r: f64) -> f64 {
    let p = (-20.0 + 30.0 * det::cos(30.0_f64.to_radians()), 30.0);
    let (t1, t2, c) = slab_round(r);
    let angle = |cx: f64, cy: f64, q: (f64, f64)| det::atan2(q.1 - cy, q.0 - cx);
    let short = |from: f64, to: f64| {
        let mut d = to - from;
        while d > PI {
            d -= 2.0 * PI;
        }
        while d < -PI {
            d += 2.0 * PI;
        }
        from + d
    };
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    let (s1, s2) = (angle(c.0, c.1, t1), angle(c.0, c.1, t2));
    let (q2, p2) = (angle(-20.0, 15.0, t2), angle(-20.0, 15.0, p));
    let total = 0.5 * (p.0 * t1.1 - t1.0 * p.1)
        + arc(c.0, c.1, r, s1, short(s1, s2))
        + arc(-20.0, 15.0, 30.0, q2, short(q2, p2));
    total.abs()
}

#[test]
fn a_lone_round_between_a_plane_and_a_cylinder_rolls_over_the_seam() {
    let seam = LOBE_SEAM.to_degrees();
    // the radius at which the wall contact reaches the seam, by bisection on the closed form
    let deg = |r: f64| {
        let (_, t2, _) = slab_round(r);
        det::atan2(t2.1 - 15.0, t2.0 + 20.0).to_degrees()
    };
    let (mut lo, mut hi) = (0.5_f64, 20.0_f64);
    assert!(deg(lo) < seam && deg(hi) > seam);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if deg(mid) < seam {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let reach = lo;
    assert!(reach > 3.0 && reach < 8.0, "reach {reach}");
    // the area oracle against a fine polygon of the same boundary
    for r in [2.0, 8.0] {
        let p = (-20.0 + 30.0 * det::cos(30.0_f64.to_radians()), 30.0);
        let (t1, t2, c) = slab_round(r);
        let n = 20000;
        let mut pts = vec![p, t1];
        let (b0, b1) = (
            det::atan2(t1.1 - c.1, t1.0 - c.0),
            det::atan2(t2.1 - c.1, t2.0 - c.0),
        );
        for i in 1..=n {
            let a = b0 + (b1 - b0) * f64::from(i) / f64::from(n);
            pts.push((c.0 + r * det::cos(a), c.1 + r * det::sin(a)));
        }
        let (w0, w1) = (det::atan2(t2.1 - 15.0, t2.0 + 20.0), 30.0_f64.to_radians());
        for i in 1..n {
            let a = w0 + (w1 - w0) * f64::from(i) / f64::from(n);
            pts.push((-20.0 + 30.0 * det::cos(a), 15.0 + 30.0 * det::sin(a)));
        }
        let mut twice = 0.0;
        for (i, q) in pts.iter().enumerate() {
            let w = pts[(i + 1) % pts.len()];
            twice += q.0 * w.1 - w.0 * q.1;
        }
        let polygon = twice.abs() / 2.0;
        let got = slab_round_area(r);
        assert!(
            (got - polygon).abs() < 1e-5 * got,
            "r {r}: {got} vs {polygon}"
        );
    }
    // the slab and the disc's segment above y = 30, h = 15 above the centre
    let segment = 900.0 * det::acos(0.5_f64) - 15.0 * (900.0_f64 - 225.0).sqrt();
    let section = 120.0 * 50.0 + segment;
    let edge = (-20.0 + 30.0 * det::cos(30.0_f64.to_radians()), 30.0);
    for corpus in [true, false] {
        if corpus {
            fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        let input = boolean(
            make_box([-60.0, -20.0, 0.0], [120.0, 50.0, LOBE_HEIGHT]).unwrap(),
            seamed_cylinder(([-20.0, 15.0], 30.0), seam, 0.0, LOBE_HEIGHT),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        for r in [2.0, reach - 0.01, reach + 0.02, 8.0, 10.0] {
            let b = input.copy().unwrap();
            let e = edge_at(&b, [edge.0, edge.1, LOBE_HEIGHT / 2.0]);
            let built = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
            // Without the corpus fixes, a contact within 0.03 past the seam is still refused, as
            // the blend failure matched exactly here (`SM_ERR`, "the faces the rails enclose
            // reach past the rails"; main refused every r past the reach here, in both modes):
            // a refusal and never a wrong body. Everything else must build.
            if !corpus
                && r > reach
                && r < reach + 0.03
                && matches!(
                    &built,
                    Err(Error::BlendFailed { status: 1001, phrase, .. })
                        // the kernel's statement, then what the session noted of the step
                        if phrase.starts_with("trim_leaks: the faces the rails enclose reach past the rails")
                )
            {
                continue;
            }
            built.unwrap_or_else(|err| panic!("corpus {corpus} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "corpus {corpus} r {r}: {report}");
            let v = b.volume(1e-9).unwrap();
            let expected = LOBE_HEIGHT * (section + slab_round_area(r));
            assert!(
                (v - expected).abs() < 1e-6,
                "corpus {corpus} r {r}: volume {v}, expected {expected}"
            );
        }
    }
}

/// The area an R `r` round takes from the corner where the disc of radius `big` about the
/// origin meets the line y = `h` (0 < h < big), the corner at (sqrt(big^2 - h^2), h): the region
/// bounded by the line from the corner to the ball's contact, the ball to its contact on the
/// circle, and the circle back to the corner, by Green's theorem over its line and two arcs.
fn disc_corner_round_area(big: f64, h: f64, r: f64) -> f64 {
    let corner = ((big * big - h * h).sqrt(), h);
    let centre = ((det::powi(big - r, 2) - det::powi(h - r, 2)).sqrt(), h - r);
    let t1 = (centre.0, h);
    let l = (big - r) / big;
    let t2 = (centre.0 / l, centre.1 / l);
    let angle = |cx: f64, cy: f64, q: (f64, f64)| det::atan2(q.1 - cy, q.0 - cx);
    let short = |from: f64, to: f64| {
        let mut d = to - from;
        while d > PI {
            d -= 2.0 * PI;
        }
        while d < -PI {
            d += 2.0 * PI;
        }
        from + d
    };
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    let (s1, s2) = (angle(centre.0, centre.1, t1), angle(centre.0, centre.1, t2));
    let (q2, p2) = (angle(0.0, 0.0, t2), angle(0.0, 0.0, corner));
    let total = 0.5 * (corner.0 * t1.1 - t1.0 * corner.1)
        + arc(centre.0, centre.1, r, s1, short(s1, s2))
        + arc(0.0, 0.0, big, q2, short(q2, p2));
    total.abs()
}

/// #17349's cover, its first fillet (`CornerR18`): R18 on the four straight edges where a disc
/// of radius 100, seamed at 35.13 deg as SolidCraft seams its cylinders, meets the flats
/// y = +-60. The (80, 60) round's contact on the disc passes its seam, 1.74 deg from the edge.
/// A round of a blend of several is proposed rolled over a smooth far edge only where its
/// acceptance after the trace can prove it, which a rail rolled across a seam onto the rest of
/// its surface is not: wrapping that proposal's sections across the seam refused this fillet
/// (`RailLeavesFace`), where the rollover recovery after the trace builds it, as on main.
#[test]
fn four_rounds_on_a_seamed_disc_build_across_its_seam() {
    fixes();
    let mut input = seamed_cylinder(([0.0, 0.0], 100.0), LOBE_SEAM.to_degrees(), 0.0, 30.0);
    for y in [60.0, -120.0] {
        let cut = make_box([-110.0, y, -5.0], [220.0, 60.0, 40.0]).unwrap();
        input = boolean(input, cut, BooleanOp::Subtract).unwrap().unwrap();
    }
    // the premise: the (80, 60) round's contact on the disc lies past the seam
    let centre_angle = det::asin(42.0_f64 / 82.0);
    assert!(centre_angle < LOBE_SEAM && det::atan2(0.6_f64, 0.8) > LOBE_SEAM);
    let corners = [[80.0, 60.0], [-80.0, 60.0], [80.0, -60.0], [-80.0, -60.0]];
    let b = input.copy().unwrap();
    let edges: Vec<usize> = corners
        .iter()
        .map(|c| edge_at(&b, [c[0], c[1], 15.0]))
        .collect();
    blend(&b, Blend::Round, &edges, &[18.0; 4], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("{err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    // the band |y| <= 60 of the disc, less the four corners' rounds; a convex round's surface
    // is fitted to the kernel's approximation tolerance (5e-6), so the volume may differ from
    // the exact balls' by at most that times the four rounds' area (each under 30 x 18 pi)
    let band = 2.0 * (60.0 * 80.0 + 10000.0 * det::asin(0.6_f64));
    let expected = 30.0 * (band - 4.0 * disc_corner_round_area(100.0, 60.0, 18.0));
    let v = b.volume(1e-9).unwrap();
    assert!(
        (v - expected).abs() < 5e-6 * 4.0 * 30.0 * 18.0 * PI,
        "volume {v}, expected {expected}"
    );
}

/// SolidCraft #18411's part: a block 56.5 x 10 x 27.5 with a pocket 28.2 by 11.8 and 4 deep cut
/// into its top y = 10, the pocket's two floor edges along z (x = 12.8 and x = 41, y = 6, 11.8
/// long) rounded R3. Each of those walls keeps a 1 wide flat (y = 9 to 10) above its floor
/// round, which runs on into it tangentially.
fn pocket_with_floor_rounds() -> Body {
    let block = make_box([1.5, 0.0, 0.0], [56.5, 10.0, 27.5]).unwrap();
    let pocket = make_box([12.8, 6.0, 7.4], [28.2, 5.0, 11.8]).unwrap();
    let b = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let floor: Vec<usize> = [12.8, 41.0]
        .iter()
        .map(|&x| edge_at(&b, [x, 6.0, 13.3]))
        .collect();
    blend(&b, Blend::Round, &floor, &[3.0; 2], &[], Corners::Filled).unwrap();
    b
}

/// The section area a rim round `r` of [`pocket_with_floor_rounds`] takes, past the 1 wide flat:
/// in the wall's frame (the wall x = 0, the top y = 0, the material x > 0, y < 0), the floor
/// round's centre is (-3, -1) and the ball's (c, -r), (c + 3)^2 + (1 - r)^2 = (3 + r)^2; the
/// region bounded by the top from the wall to the ball's contact (c, 0), the ball to its contact
/// on the floor round, the floor round up to the flat's end (0, -1) and the flat, by Green's
/// theorem over its two lines and two arcs.
fn pocket_rim_area(r: f64) -> f64 {
    let c = (det::powi(3.0 + r, 2) - det::powi(r - 1.0, 2)).sqrt() - 3.0;
    let to_floor = det::atan2(-1.0 + r, -3.0 - c);
    let floor_contact = (
        -3.0 - 3.0 * det::cos(to_floor),
        -1.0 - 3.0 * det::sin(to_floor),
    );
    let on_floor = det::atan2(floor_contact.1 + 1.0, floor_contact.0 + 3.0);
    let arc = |cx: f64, cy: f64, rad: f64, from: f64, to: f64| {
        0.5 * (rad * rad * (to - from) + cx * rad * (det::sin(to) - det::sin(from))
            - cy * rad * (det::cos(to) - det::cos(from)))
    };
    let ball_to = det::atan2(floor_contact.1 + r, floor_contact.0 - c).rem_euclid(2.0 * PI);
    let total = arc(c, -r, r, PI / 2.0, ball_to) + arc(-3.0, -1.0, 3.0, on_floor, 0.0);
    total.abs()
}

/// The rims along z of [`pocket_with_floor_rounds`]'s walls at `xs` rounded R2.5 in one blend:
/// built, valid at the full check, the input's faces, edges, vertices and shells (each rim's
/// round takes its wall's flat and adds one face), each round its exact class, the cylinder of
/// radius 2.5 along z about (41 + c, 7.5) or (12.8 - c, 7.5), and the volume the input's less
/// [`pocket_rim_area`] along the pocket's 11.8 for each.
fn assert_pocket_rims_round(xs: &[f64]) {
    use solidcore::surface::surface::SurfaceKind;
    let r = 2.5;
    fixes();
    let b = pocket_with_floor_rounds();
    let before = b.volume(1e-9).unwrap();
    let (_, input) = common::kernel_copy(&b);
    let topology = (
        input.face_list().len(),
        input.edge_list().len(),
        input.vertex_list().len(),
        input.shells().len(),
    );
    assert_eq!(topology, (13, 30, 20, 2), "the input");
    let rims: Vec<usize> = xs.iter().map(|&x| edge_at(&b, [x, 10.0, 13.3])).collect();
    blend(
        &b,
        Blend::Round,
        &rims,
        &vec![r; xs.len()],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|err| panic!("rims {xs:?}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "rims {xs:?}: {report}");
    let (_, brep) = common::kernel_copy(&b);
    let counts = (
        brep.face_list().len(),
        brep.edge_list().len(),
        brep.vertex_list().len(),
        brep.shells().len(),
    );
    assert_eq!(
        counts, topology,
        "rims {xs:?}: faces, edges, vertices, shells"
    );
    let c = (det::powi(3.0_f64 + r, 2) - det::powi(r - 1.0, 2)).sqrt() - 3.0;
    for &x in xs {
        let axis_x = if x > 20.0 { x + c } else { x - c };
        let rounds = brep
            .face_list()
            .iter()
            .filter(|&&f| {
                let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
                match surface.kind() {
                    SurfaceKind::Cone(cone)
                        if cone.is_cylinder() && (cone.bot_radius() - r).abs() < 1e-9 =>
                    {
                        let place = cone.rev().position();
                        let (o, a) = (place.origin(), place.z_axis());
                        det::hypot(o.x - axis_x, o.y - (10.0 - r)) < 1e-9
                            && det::hypot(a.x, a.y) < 1e-9 * a.length()
                    }
                    _ => false,
                }
            })
            .count();
        assert_eq!(rounds, 1, "rims {xs:?}: the round's cylinder at x {x}");
    }
    let expected = before - xs.len() as f64 * 11.8 * pocket_rim_area(r);
    let v = b.volume(1e-9).unwrap();
    assert!(
        (v - expected).abs() < 1e-6,
        "rims {xs:?}: volume {v}, expected {expected}"
    );
}

/// SolidCraft #18411: R2.5 on both rims along z of the pocket in one fillet. The 1 wide flat under
/// each rim is narrower than the ball reaches, so each round rolls over the flat's smooth lower
/// edge onto the floor round, the whole length. Each rim alone builds (a lone round, its rollover
/// decided in closed form); both in one blend were refused as having no room (SolidCraft: "the
/// largest radius that fits is 1 mm"), because each rolled rail ends on the pocket's end walls,
/// faces across its floor round's edges.
#[test]
fn both_pocket_rims_roll_onto_their_floor_rounds_in_one_fillet() {
    assert_pocket_rims_round(&[41.0]);
    assert_pocket_rims_round(&[12.8]);
    assert_pocket_rims_round(&[41.0, 12.8]);
}

#[test]
fn the_pocket_rim_area_oracle_agrees_with_a_polygon() {
    // the closed form against a fine polygon of the same boundary, in the wall's frame
    for r in [1.5_f64, 2.0, 2.5, 3.0] {
        let c = (det::powi(3.0 + r, 2) - det::powi(r - 1.0, 2)).sqrt() - 3.0;
        let ball = (c, -r);
        let to_floor = det::atan2(ball.1 + 1.0, ball.0 + 3.0);
        let contact = (
            -3.0 + 3.0 * det::cos(to_floor),
            -1.0 + 3.0 * det::sin(to_floor),
        );
        let (from, to) = (
            PI / 2.0,
            det::atan2(contact.1 - ball.1, contact.0 - ball.0).rem_euclid(2.0 * PI),
        );
        let mut pts = vec![(0.0, -1.0), (0.0, 0.0)];
        let n = 20000;
        for i in 0..=n {
            let t = from + (to - from) * f64::from(i) / f64::from(n);
            pts.push((ball.0 + r * det::cos(t), ball.1 + r * det::sin(t)));
        }
        for i in 1..n {
            let t = to_floor + (0.0 - to_floor) * f64::from(i) / f64::from(n);
            pts.push((-3.0 + 3.0 * det::cos(t), -1.0 + 3.0 * det::sin(t)));
        }
        let mut twice = 0.0;
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            twice += p.0 * q.1 - q.0 * p.1;
        }
        let polygon = twice.abs() / 2.0;
        let closed = pocket_rim_area(r);
        assert!(
            (polygon - closed).abs() < 1e-6,
            "r {r}: {polygon} vs {closed}"
        );
    }
}

/// Controls for #18411: a rim along z of [`pocket_with_floor_rounds`] rounded R2.5 together with
/// a round that meets it, at its edge (a rim along x, R2.5 or R1) or on a face it may roll off
/// or onto (the floor round's end arc at z = 7.4, R1), is not apart from it: its rollover is
/// proposed from the ball's sections and proved after the trace, as on main. Each is refused
/// today (the three rims as running into the material, naming 0.99 mm; the others as having no
/// room); the check here is that none builds an invalid body.
#[test]
fn pocket_rim_rounds_meeting_another_round_build_valid_or_are_refused() {
    fixes();
    let arc = [
        38.0 + 3.0 * std::f64::consts::FRAC_1_SQRT_2,
        9.0 - 3.0 * std::f64::consts::FRAC_1_SQRT_2,
        7.4,
    ];
    let cases: [(&[[f64; 3]], &[f64]); 4] = [
        (
            &[[41.0, 10.0, 13.3], [12.8, 10.0, 13.3], [26.9, 10.0, 7.4]],
            &[2.5; 3],
        ),
        (&[[41.0, 10.0, 13.3], [26.9, 10.0, 19.2]], &[2.5, 1.0]),
        (&[[41.0, 10.0, 13.3], arc], &[2.5, 1.0]),
        (
            &[[41.0, 10.0, 13.3], [12.8, 10.0, 13.3], arc],
            &[2.5, 2.5, 1.0],
        ),
    ];
    for (points, radii) in cases {
        let b = pocket_with_floor_rounds();
        let edges: Vec<usize> = points.iter().map(|&p| edge_at(&b, p)).collect();
        if blend(&b, Blend::Round, &edges, radii, &[], Corners::Filled).is_ok() {
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{points:?}: {report}");
        }
    }
}

/// The hole's radius, the slots' width and the heights of the hole's floor and the block's
/// top in [`slotted_hole`].
const HOLE_R: f64 = 2.94;
const SLOT_W: f64 = 1.0;
const HOLE_FLOOR: f64 = 4.4;
const BLOCK_TOP: f64 = 8.0;

/// SolidCraft #18830's part: a block 20 x 20 x 8 with a blind hole of radius 2.94 down to
/// z = 4.4 (a magnet pocket; its cylinder's seam runs along x > 0), and a radial slot 1 wide
/// cut to the hole's floor at each angle of `slots` (degrees from x), each reaching 0.5 past
/// the hole with a round end. A slot at 14.8 degrees has its sides at 5 and 24.6 degrees on
/// the hole's wall, so the seam leaves a strip of wall 0.26 wide (5 degrees) beside the slot.
fn slotted_hole(slots: &[f64]) -> Body {
    use solidcore_ops::make_cylinder;
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, BLOCK_TOP]).unwrap();
    let hole = make_cylinder([0.0, 0.0, HOLE_FLOOR], HOLE_R, 4.0).unwrap();
    let mut b = boolean(block, hole, BooleanOp::Subtract).unwrap().unwrap();
    for &deg in slots {
        let (s, c) = det::sin_cos(deg.to_radians());
        let at =
            |along: f64, across: f64| [along * c - across * s, along * s + across * c, HOLE_FLOOR];
        let reach = HOLE_R + 0.5;
        let outline = [
            Curve::Line {
                start: at(0.0, -SLOT_W / 2.0),
                end: at(reach, -SLOT_W / 2.0),
            },
            Curve::Arc {
                center: at(reach, 0.0),
                axis: [0.0, 0.0, 1.0],
                reference: [s, -c, 0.0],
                radius: SLOT_W / 2.0,
                start: 0.0,
                end: PI,
            },
            Curve::Line {
                start: at(reach, SLOT_W / 2.0),
                end: at(0.0, SLOT_W / 2.0),
            },
            Curve::Line {
                start: at(0.0, SLOT_W / 2.0),
                end: at(0.0, -SLOT_W / 2.0),
            },
        ];
        let slot = extrude(
            &outline,
            [0.0, 0.0, 1.0],
            4.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        b = boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap();
    }
    b
}

/// The edges where the slot at `deg` meets the hole's wall, on its side at `+0.5` across and
/// at `-0.5`, as `(side, edge index)`.
fn slot_roots(b: &Body, deg: f64) -> [usize; 2] {
    let (s, c) = det::sin_cos(deg.to_radians());
    let along = (HOLE_R * HOLE_R - SLOT_W * SLOT_W / 4.0).sqrt();
    let mid = (HOLE_FLOOR + BLOCK_TOP) / 2.0;
    [SLOT_W / 2.0, -SLOT_W / 2.0]
        .map(|across| edge_at(b, [along * c - across * s, along * s + across * c, mid]))
}

/// The section area a round `r` takes where a slot's side (a plane `h` from the slot's middle)
/// meets the hole's wall (a circle of radius `R`, the material outside it): the ball's centre
/// is `r` from the side, into the material, and `R + r` from the hole's axis; the area is the
/// triangle of the corner and the ball's two contacts, less the ball's segment and the hole's
/// segment between them.
fn root_area(big_r: f64, r: f64, h: f64) -> f64 {
    let corner = ((big_r * big_r - h * h).sqrt(), h);
    let centre = (
        (det::powi(big_r + r, 2) - det::powi(h + r, 2)).sqrt(),
        h + r,
    );
    let on_side = (centre.0, h);
    let on_hole = (
        centre.0 * big_r / (big_r + r),
        centre.1 * big_r / (big_r + r),
    );
    let triangle = ((on_side.0 - corner.0) * (on_hole.1 - corner.1)
        - (on_hole.0 - corner.0) * (on_side.1 - corner.1))
        .abs()
        / 2.0;
    let segment = |rad: f64, p: (f64, f64), q: (f64, f64)| {
        let chord = det::hypot(p.0 - q.0, p.1 - q.1);
        let angle = 2.0 * det::asin(chord / (2.0 * rad));
        rad * rad / 2.0 * (angle - det::sin(angle))
    };
    triangle - segment(r, on_side, on_hole) - segment(big_r, on_hole, corner)
}

/// SolidCraft #18830: R0.5 on both edges where a slot meets the hole, in one fillet, the slot's
/// side at 5 degrees past the hole's seam. The 0.26 wide strip of wall between that side and
/// the seam is narrower than the ball reaches, so that round rolls over the seam onto the rest
/// of the wall, the whole length. Each edge alone builds (a lone round, decided in closed form);
/// both together were refused ("Corner Edge Computation Failure"), because the other round's
/// edge is an edge of the wall it rolls onto, which sent it to the ball's sections, and they do
/// not roll a rail over a seam onto its own surface.
///
/// Closed form: the rounds are apart (the slot's two sides), each takes `root_area` along the
/// hole's depth, and each is a cylinder of radius 0.5 along z about its ball's centre.
#[test]
fn slot_roots_beside_a_hole_s_seam_round_in_one_fillet() {
    use solidcore::surface::surface::SurfaceKind;
    let r = 0.5;
    fixes();
    for deg in [14.8, -14.8] {
        let b = slotted_hole(&[deg]);
        let before = b.volume(1e-9).unwrap();
        let roots = slot_roots(&b, deg);
        blend(&b, Blend::Round, &roots, &[r; 2], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("slot at {deg}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "slot at {deg}: {report}");
        let expected = before - 2.0 * (BLOCK_TOP - HOLE_FLOOR) * root_area(HOLE_R, r, SLOT_W / 2.0);
        let v = b.volume(1e-9).unwrap();
        assert!(
            (v - expected).abs() < 1e-6,
            "slot at {deg}: volume {v}, expected {expected}"
        );
        let (_, brep) = common::kernel_copy(&b);
        let centre_along = (det::powi(HOLE_R + r, 2) - det::powi(SLOT_W / 2.0 + r, 2)).sqrt();
        let (s, c) = det::sin_cos(f64::to_radians(deg));
        for across in [SLOT_W / 2.0 + r, -(SLOT_W / 2.0 + r)] {
            let (x, y) = (centre_along * c - across * s, centre_along * s + across * c);
            let rounds = brep
                .face_list()
                .iter()
                .filter(|&&f| {
                    let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
                    match surface.kind() {
                        SurfaceKind::Cone(cone)
                            if cone.is_cylinder() && (cone.bot_radius() - r).abs() < 1e-9 =>
                        {
                            let place = cone.rev().position();
                            let (o, a) = (place.origin(), place.z_axis());
                            det::hypot(o.x - x, o.y - y) < 1e-9
                                && det::hypot(a.x, a.y) < 1e-9 * a.length()
                        }
                        _ => false,
                    }
                })
                .count();
            assert_eq!(rounds, 1, "slot at {deg}: the round about ({x}, {y})");
        }
    }
}

/// The angle on the hole's wall between a slot's middle and its side, in degrees: the side
/// is the line `SLOT_W / 2` from the slot's middle.
fn slot_half_angle() -> f64 {
    det::asin(SLOT_W / 2.0 / HOLE_R).to_degrees()
}

/// Controls for #18830: a second slot on the far side of the hole's seam, all four roots of
/// both slots rounded R0.5 in one fillet. The first slot (at 14.8 degrees, a side 5 degrees
/// past the seam) rolls one round over the seam onto the wall the second slot's near side
/// stands on. With that side `past` degrees the other way from the seam, the round on it
/// takes about 7.1 degrees of wall (its ball touches the wall 0.36 from its edge) and the
/// rolled round about 2.1 degrees past the seam, so the bands overlap below about 9.2 degrees:
/// at 8 and 9 degrees the fillet is refused as having no room; at 12 and 20 degrees all four
/// rounds build, each its exact [`root_area`] along the hole's depth. At 5 degrees (slots at
/// 14.8 and -14.8) both near sides roll over the seam, from opposite sides, and their bands
/// overlap: [`slot_roots_rolling_over_one_seam_from_both_sides_are_not_apart`].
#[test]
fn slot_roots_on_both_sides_of_a_hole_s_seam_build_apart_or_are_refused_overlapping() {
    let r = 0.5;
    fixes();
    let area = root_area(HOLE_R, r, SLOT_W / 2.0);
    for past in [8.0, 9.0, 12.0, 20.0] {
        let slots = [14.8, -(past + slot_half_angle())];
        let b = slotted_hole(&slots);
        let before = b.volume(1e-9).unwrap();
        let mut edges = slot_roots(&b, slots[0]).to_vec();
        edges.extend(slot_roots(&b, slots[1]));
        let result = blend(&b, Blend::Round, &edges, &[r; 4], &[], Corners::Filled);
        if past < 10.0 {
            assert!(
                matches!(
                    result,
                    Err(Error::NoRoomBecause {
                        why: RoomReason::BandsOverlap,
                        ..
                    })
                ),
                "side {past} degrees past the seam: {result:?}"
            );
            continue;
        }
        result.unwrap_or_else(|err| panic!("side {past} degrees past the seam: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "side {past} degrees past the seam: {report}"
        );
        let expected = before - 4.0 * (BLOCK_TOP - HOLE_FLOOR) * area;
        let v = b.volume(1e-9).unwrap();
        assert!(
            (v - expected).abs() < 1e-6,
            "side {past} degrees past the seam: volume {v}, expected {expected}"
        );
    }
}

/// Controls for #18830: slots at 14.8 and -14.8 degrees put a side 5 degrees either side of
/// the hole's seam, and both those rounds roll over the seam, from opposite sides, so their
/// bands overlap. Each round's closed form rolls over the seam, so neither is apart from the
/// other: both go to the ball's sections, as on main, and the fillet is refused there as the
/// bands overlap, in either order of the edges. (Taken as apart, each would roll in closed form
/// and the overlap would surface later, as an edge of the fillet that maps back to no edge.)
#[test]
fn slot_roots_rolling_over_one_seam_from_both_sides_are_not_apart() {
    fixes();
    let slots = [14.8, -14.8];
    for reversed in [false, true] {
        let b = slotted_hole(&slots);
        let mut edges = slot_roots(&b, slots[0]).to_vec();
        edges.extend(slot_roots(&b, slots[1]));
        if reversed {
            edges.reverse();
        }
        match blend(&b, Blend::Round, &edges, &[0.5; 4], &[], Corners::Filled) {
            Err(Error::NoRoomBecause {
                why: RoomReason::BandsOverlap,
                ..
            }) => {}
            other => panic!("edges reversed {reversed}: {other:?}"),
        }
    }
}

/// #19242: the slots of [`slot_roots_beside_a_hole_s_seam_round_in_one_fillet`] and
/// [`slot_roots_on_both_sides_of_a_hole_s_seam_build_apart_or_are_refused_overlapping`]. The
/// round that rolls over the seam is taken as apart although another round stands on the wall
/// it rolls onto, so only the bands' check compares the two (it always runs: WR-542 is no
/// longer a flag). Where the bands overlap (the second slot's near side 8 or 9 degrees past the
/// seam) the fillet is refused as having no room (with the check skipped, the overlap surfaced
/// later as "no fillet B-rep edge matches the fillet edge"). Where they don't, the fillet
/// builds, valid.
#[test]
fn slot_roots_beside_a_hole_s_seam_have_their_bands_checked() {
    let r = 0.5;
    let one_slot = |deg: f64| (vec![deg], 2, true);
    let two_slots = |past: f64| (vec![14.8, -(past + slot_half_angle())], 4, past > 10.0);
    fixes();
    for (slots, n, builds) in [
        one_slot(14.8),
        one_slot(-14.8),
        two_slots(8.0),
        two_slots(9.0),
        two_slots(12.0),
        two_slots(20.0),
    ] {
        let b = slotted_hole(&slots);
        let mut edges = Vec::new();
        for &deg in &slots {
            edges.extend(slot_roots(&b, deg));
        }
        let result = blend(&b, Blend::Round, &edges, &vec![r; n], &[], Corners::Filled).map(|_| {
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "slots {slots:?}: {report}");
            b.volume(1e-9).unwrap()
        });
        match result {
            Err(Error::NoRoomBecause {
                why: RoomReason::BandsOverlap,
                ..
            }) if !builds => {}
            Ok(v) if builds => assert!(v.is_finite() && v > 0.0, "slots {slots:?}: volume {v}"),
            other => panic!("slots {slots:?}: {other:?}"),
        }
    }
}

/// The tube's radius, the Root rounds' radius, the fin's thickness and the height of its top.
const TUBE: f64 = 10.0;
const ROOT: f64 = 1.0;
const FIN: f64 = 0.62;
const FIN_TOP: f64 = 55.0;

/// #19476's part with its fin at `y0`: a tube of radius [`TUBE`] and height 75 about z (its seam
/// the ruling x = 10, y = 0) with a fin 6 long, [`FIN`] thick and [`FIN_TOP`] high standing on it
/// at x = 9..15, its sides the planes y = `y0` and y = `y0` + [`FIN`]. The fin's root, where its
/// sides meet the tube, is rounded [`ROOT`]: two rounds the height of the fin, each tangent into
/// the tube and into its side, ending flush with the fin's top.
fn tube_with_fin(y0: f64) -> Body {
    use solidcore_ops::make_cylinder;
    let tube = make_cylinder([0.0, 0.0, 0.0], TUBE, 75.0).unwrap();
    let fin = make_box([9.0, y0, 0.0], [6.0, FIN, FIN_TOP]).unwrap();
    let b = boolean(tube, fin, BooleanOp::Union).unwrap().unwrap();
    let on_tube = |y: f64| [(TUBE * TUBE - y * y).sqrt(), y, 30.0];
    blend(
        &b,
        Blend::Round,
        &[edge_at(&b, on_tube(y0 + FIN)), edge_at(&b, on_tube(y0))],
        &[ROOT, ROOT],
        &[],
        Corners::Filled,
    )
    .unwrap();
    b
}

/// One side of the fin (the plane y = `y`, its Root round's axis at y = `yc`) under the fin top's
/// round `r`: W, where the Root round's top arc meets the side's top edge (the Root round's axis
/// moved onto the side); V, where that arc meets the tube; and W's distance from the tube's axis.
fn fin_side(y: f64, yc: f64) -> ([f64; 2], [f64; 2], f64) {
    let d = TUBE + ROOT;
    let cx = (d * d - yc * yc).sqrt();
    ([cx, y], [TUBE / d * cx, TUBE / d * yc], det::hypot(cx, y))
}

/// The volume the fin top's round `r` adds to [`tube_with_fin`]: the round is the torus the ball
/// sweeps about the tube's axis (its centre [`TUBE`] + r from the axis, r above the fin's top),
/// over the fin top's face, cut flush with the fin's sides and the Root rounds continued upward
/// (docs/generic-blend.md 3.4). At distance p from the axis the torus stands
/// r - sqrt(r^2 - (TUBE + r - p)^2) above the top, and the face spans the angle from one side to
/// the other: on each side its boundary is the Root round's arc (the circle of radius [`ROOT`]
/// about the Root ball's centre, [`TUBE`] + [`ROOT`] from the axis) up to W, then the side's
/// line. With p = TUBE + r - r sin(phi) the integrand is smooth; Simpson's rule between the
/// values of phi where a side's boundary passes W. For r up to 2 [`ROOT`] (the circle of radius
/// p meets the Root rounds' circles) and a fin longer than r.
fn fin_top_round_volume(y0: f64, r: f64) -> f64 {
    let y1 = y0 + FIN;
    let d = TUBE + ROOT;
    let (_, _, wp) = fin_side(y1, y1 + ROOT);
    let (_, _, wm) = fin_side(y0, y0 - ROOT);
    let centre = |yc: f64| det::atan2(yc, (d * d - yc * yc).sqrt());
    let (ap, am) = (centre(y1 + ROOT), centre(y0 - ROOT));
    let span = |p: f64| {
        // the angle at the tube's axis between a Root ball's centre and where the circle of
        // radius p meets that ball's circle
        let delta = det::acos(((p * p + d * d - ROOT * ROOT) / (2.0 * d * p)).min(1.0));
        let hi = if p < wp {
            ap - delta
        } else {
            det::asin(y1 / p)
        };
        let lo = if p < wm {
            am + delta
        } else {
            det::asin(y0 / p)
        };
        hi - lo
    };
    let f = |phi: f64| {
        let p = TUBE + r - r * det::sin(phi);
        r * (1.0 - det::cos(phi)) * p * span(p) * r * det::cos(phi)
    };
    let mut cuts = vec![0.0, PI / 2.0];
    for w in [wp, wm] {
        let s = (TUBE + r - w) / r;
        if s > 0.0 && s < 1.0 {
            cuts.push(det::asin(s));
        }
    }
    cuts.sort_by(f64::total_cmp);
    let simpson = |a: f64, b: f64| {
        let n = 4000;
        let h = (b - a) / f64::from(n);
        let inner: f64 = (1..n)
            .map(|i| f(a + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 })
            .sum();
        (f(a) + f(b) + inner) * h / 3.0
    };
    cuts.windows(2).map(|w| simpson(w[0], w[1])).sum()
}

/// The edge of the fin's top against the tube that the fin top's round is asked on: the piece
/// of the tube's circle at z = [`FIN_TOP`] through y = `y0` + 0.2.
fn fin_top_edge(b: &Body, y0: f64) -> usize {
    let y = y0 + 0.2;
    edge_at(b, [(TUBE * TUBE - y * y).sqrt(), y, FIN_TOP])
}

/// The fin top's round `r` on [`tube_with_fin`]`(y0)`, checked: built, a valid closed solid, its
/// volume the closed form's, its faces and edges where the torus, the tube, the fin's top, the
/// fin's sides and the Root rounds continued upward put them. Returns the body's total face,
/// edge and vertex counts (checked here against Euler's formula for a closed genus 0 solid).
fn assert_fin_top_round_rolls_over(y0: f64, r: f64) -> (usize, usize, usize) {
    use solidcore::query::api_queries::{brep_is_closed_manifold, face_internal_point};
    let b = tube_with_fin(y0);
    let before = b.volume(1e-9).unwrap();
    blend(
        &b,
        Blend::Round,
        &[fin_top_edge(&b, y0)],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|err| panic!("y0 {y0} r {r}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "y0 {y0} r {r}: {report}");
    let added = b.volume(1e-9).unwrap() - before;
    let want = fin_top_round_volume(y0, r);
    // each volume is asked to 1e-9
    assert!(
        (added - want).abs() <= 2e-9,
        "y0 {y0} r {r}: added {added}, the closed form {want}"
    );

    let (k, mut brep) = common::kernel_copy(&b);
    assert!(
        brep_is_closed_manifold(&brep).unwrap(),
        "y0 {y0} r {r}: not closed"
    );
    let y1 = y0 + FIN;
    let sides = [(y1, y1 + ROOT), (y0, y0 - ROOT)];
    let torus = |p: &solidcore::Vec3| {
        det::hypot(det::hypot(p.x, p.y) - (TUBE + r), p.z - (FIN_TOP + r)) - r
    };
    // the distance from the Root round whose axis is at y = yc
    let root = |p: &solidcore::Vec3, yc: f64| {
        let ([cx, _], _, _) = fin_side(yc, yc);
        det::hypot(p.x - cx, p.y - yc) - ROOT
    };
    // on the fin's top face: between the sides, or beside one within its Root round's cap
    let on_top = |p: &solidcore::Vec3, tol: f64| {
        (p.y >= y0 - tol && p.y <= y1 + tol)
            || sides.iter().any(|&(y, yc)| {
                let (w, _, _) = fin_side(y, yc);
                (p.y - y) * (yc - y) > 0.0 && p.x <= w[0] + tol && root(p, yc) >= -tol
            })
    };
    let near = |p: &solidcore::Vec3, q: [f64; 3], tol: f64| {
        (p.x - q[0]).abs() <= tol && (p.y - q[1]).abs() <= tol && (p.z - q[2]).abs() <= tol
    };

    // the edges on the torus, each within its own tolerance of it
    let (mut tube_rail, mut top_rail) = (Vec::new(), 0);
    let mut ribs = [0; 2];
    let mut walls = [0; 2];
    for &e in brep.edge_list() {
        let edge = brep.edge(e).unwrap();
        let curve = edge.curve.as_ref().unwrap();
        let tol = solidcore::topology::edge::tolerance(&brep, e).unwrap();
        let pts: Vec<_> = (0..=64)
            .map(|i| {
                curve
                    .evaluate_point(&k, edge.interval.evaluate(f64::from(i) / 64.0))
                    .unwrap()
            })
            .collect();
        if !pts.iter().all(|p| torus(p).abs() <= tol) {
            continue;
        }
        let (first, last) = (&pts[0], &pts[64]);
        if pts
            .iter()
            .all(|p| (det::hypot(p.x, p.y) - TUBE).abs() <= tol)
        {
            // the rail on the tube: r above the fin's top
            assert!(
                pts.iter().all(|p| (p.z - FIN_TOP - r).abs() <= tol),
                "y0 {y0} r {r}: {e:?}"
            );
            tube_rail.extend(pts.iter().map(|p| det::atan2(p.y, p.x)));
        } else if pts.iter().all(|p| (p.z - FIN_TOP).abs() <= tol) {
            // the rail on the fin's top: on that face all along
            for p in &pts {
                assert!(
                    on_top(p, tol),
                    "y0 {y0} r {r}: the rail on the fin's top leaves it at {p:?}"
                );
            }
            top_rail += 1;
        }
        for (i, &(y, yc)) in sides.iter().enumerate() {
            let (w, v, rho) = fin_side(y, yc);
            // where the torus crosses the Root round's line through W: past W the round ends
            // on the side, before it on the Root round's top arc
            let past = rho < TUBE + r;
            let h = ((rho - TUBE) * (TUBE + 2.0 * r - rho)).max(0.0).sqrt();
            let s = [w[0], w[1], FIN_TOP + r - h];
            let on_tube = [v[0], v[1], FIN_TOP + r];
            if pts.iter().all(|p| root(p, yc).abs() <= tol)
                && pts.iter().any(|p| p.z > FIN_TOP + tol)
            {
                // the rib on the Root round continued: from the tube rail's end down to S
                let ends = |a: &solidcore::Vec3, z: &solidcore::Vec3| {
                    near(a, on_tube, tol) && (!past || near(z, s, tol))
                };
                assert!(
                    ends(first, last) || ends(last, first),
                    "y0 {y0} r {r}: rib {first:?} {last:?}"
                );
                ribs[i] += 1;
            }
            if past
                && pts.iter().all(|p| (p.y - y).abs() <= tol)
                && pts.iter().any(|p| p.z > FIN_TOP + tol)
            {
                // the rib on the side continued: from S down to the rail's end on the side's edge
                let rail_end = [((TUBE + r) * (TUBE + r) - y * y).sqrt(), y, FIN_TOP];
                let ends = |a: &solidcore::Vec3, z: &solidcore::Vec3| {
                    near(a, s, tol) && near(z, rail_end, tol)
                };
                assert!(
                    ends(first, last) || ends(last, first),
                    "y0 {y0} r {r}: wall {first:?} {last:?}"
                );
                walls[i] += 1;
            }
        }
    }
    assert!(top_rail > 0, "y0 {y0} r {r}: no rail on the fin's top");
    // the rail on the tube runs from one Root round's tangent line to the other's
    let (lo, hi) = tube_rail
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &a| (lo.min(a), hi.max(a)));
    let angle = |(y, yc): (f64, f64)| {
        let (_, v, _) = fin_side(y, yc);
        det::atan2(v[1], v[0])
    };
    assert!(
        (hi - angle(sides[0])).abs() <= 1e-9 && (lo - angle(sides[1])).abs() <= 1e-9,
        "y0 {y0} r {r}: the tube rail spans {lo} to {hi}"
    );
    for (i, &(y, yc)) in sides.iter().enumerate() {
        let past = fin_side(y, yc).2 < TUBE + r;
        assert_eq!(ribs[i], 1, "y0 {y0} r {r}: ribs on the Root round at y {y}");
        assert_eq!(
            walls[i],
            usize::from(past),
            "y0 {y0} r {r}: ribs on the side y {y}"
        );
    }

    // the faces above the fin's top: the torus, the tube and its top, and the Root rounds and
    // the sides continued upward; nothing else
    let mut on_torus = 0;
    for &f in &brep.face_list().to_vec() {
        let p = face_internal_point(&k, &mut brep, f).unwrap();
        let tol = brep.face(f).unwrap().tolerance.max(brep.tolerance());
        if p.z <= FIN_TOP + tol {
            continue;
        }
        if torus(&p).abs() <= tol {
            on_torus += 1;
            continue;
        }
        let known = (det::hypot(p.x, p.y) - TUBE).abs() <= tol
            || (p.z - 75.0).abs() <= tol
            || sides
                .iter()
                .any(|&(y, yc)| root(&p, yc).abs() <= tol || (p.y - y).abs() <= tol);
        assert!(
            known,
            "y0 {y0} r {r}: a face above the fin's top through {p:?}"
        );
    }
    assert!(on_torus > 0, "y0 {y0} r {r}: no face on the torus");
    let counts = (
        brep.face_list().len(),
        brep.edge_list().len(),
        brep.vertex_list().len(),
    );
    assert_eq!(
        counts.2 + counts.0,
        counts.1 + 2,
        "y0 {y0} r {r}: V - E + F is not 2"
    );
    counts
}

/// The closed form of the fin top's round is the kernel's where the round already builds: below
/// the radius at which its rail on the fin's top reaches a side's top edge (the ball over W,
/// [`fin_side`]), with the fin on the seam's plane (#19476's part) and off it.
#[test]
fn a_fin_top_round_that_stays_on_the_root_rounds_adds_the_closed_form() {
    fixes();
    for (y0, r) in [(-0.62, 0.5), (-0.62, 0.85), (-0.31, 0.85)] {
        let b = tube_with_fin(y0);
        let before = b.volume(1e-9).unwrap();
        blend(
            &b,
            Blend::Round,
            &[fin_top_edge(&b, y0)],
            &[r],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|err| panic!("y0 {y0} r {r}: {err:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "y0 {y0} r {r}"
        );
        let added = b.volume(1e-9).unwrap() - before;
        let want = fin_top_round_volume(y0, r);
        assert!(
            (added - want).abs() <= 2e-9,
            "y0 {y0} r {r}: added {added}, the closed form {want}"
        );
    }
}

/// #19476: the fin top's round at 1, past the radius at which its rail reaches the fin's sides'
/// top edges (0.926 with the fin across the seam), is the Roll-over's concave chain asked on its
/// own, the tube in the convex round's place: it rolls over the Root rounds and the fin's sides
/// continued. The tube's seam splits the asked edge between the fin's sides, so the round runs
/// on across the seam's vertex and has a cliff at each end.
#[test]
fn a_fin_top_round_past_the_fin_s_sides_rolls_over_the_root_rounds() {
    fixes();
    // 13 faces: the tube's side, top and bottom, the fin's end and two sides and top, the two Root
    // rounds, their two continuations above the fin's top, and the torus, which the seam (the
    // fin's sides straddle it) cuts in two. The edge and vertex totals follow from those faces'
    // boundaries and are tied to them by V - E + F = 2 (21 - 32 + 13), which the helper asserts.
    assert_eq!(
        assert_fin_top_round_rolls_over(-0.31, 1.0),
        (13, 32, 21),
        "faces, edges, vertices"
    );
}

/// #19476 with the fin clear of the tube's seam (y from 2 to 2.62): one edge, a cliff at each
/// end. At the side y = 2.62 the rail passes W (0.713 from the tube) onto the side's top edge;
/// at y = 2 it ends on the Root round's top arc (W is 1.136 from the tube).
#[test]
fn a_fin_top_round_on_a_tube_with_its_seam_elsewhere_rolls_over_the_root_rounds() {
    fixes();
    // 12 faces: the same as with the seam in the fin, but the torus is one face (the seam is
    // clear of the fin), so one face, and with it the seam's two edges and one vertex on the
    // torus, fewer. V - E + F = 2 holds: 19 - 29 + 12.
    assert_eq!(
        assert_fin_top_round_rolls_over(2.0, 1.0),
        (12, 29, 19),
        "faces, edges, vertices"
    );
}

/// The kernel's decision: the fin top's edge, with the piece it runs on into across the seam's
/// vertex, is the Roll-over's concave chain, a V at each Root round's tangent line.
#[test]
fn a_fin_top_edge_on_a_tube_is_the_roll_overs_concave_chain() {
    use solidcore::blend::blend_corner::rollover::{concave_chain_ends, is_concave_chain};
    fixes();
    for y0 in [-0.62, -0.31, 2.0] {
        let b = tube_with_fin(y0);
        let pick = fin_top_edge(&b, y0);
        let (k, mut brep) = common::kernel_copy(&b);
        let edges = [brep.edge_list()[pick]];
        assert!(is_concave_chain(&k, &mut brep, &edges).unwrap(), "y0 {y0}");
        let ends = concave_chain_ends(&k, &mut brep, &edges).unwrap();
        let mut at: Vec<[f64; 2]> = ends
            .iter()
            .map(|&v| {
                let p = brep.vertex(v).unwrap().point;
                assert!((p.z - FIN_TOP).abs() < 1e-9);
                [p.x, p.y]
            })
            .collect();
        at.sort_by(|a, b| a[1].total_cmp(&b[1]));
        let y1 = y0 + FIN;
        let want = [fin_side(y0, y0 - ROOT).1, fin_side(y1, y1 + ROOT).1];
        assert_eq!(at.len(), 2, "y0 {y0}: {at:?}");
        for (a, w) in at.iter().zip(&want) {
            assert!(
                (a[0] - w[0]).abs() < 1e-9 && (a[1] - w[1]).abs() < 1e-9,
                "y0 {y0}: {a:?} {w:?}"
            );
        }
    }
}

/// #19505, #19476's own part: the fin's side y = 0 lies in the plane of the tube's seam, so the
/// seam's vertex on the asked edge is where the round's rail on the fin's top crosses the side's
/// top edge, and the round has no whole section there for the two pieces to join at. The pass
/// turns the tube's seam off the edge in its own copy, rolls over the Root rounds as on a tube
/// whose seam is elsewhere, and puts the seam back.
#[test]
fn a_fin_top_round_whose_seam_lies_in_the_fin_s_side_rolls_over_the_root_rounds() {
    fixes();
    assert_fin_top_round_rolls_over(-0.62, 1.0);
}

/// The seam edges of `b` (both sides on one face), each as its two ends, the lower first.
fn seams(b: &Body) -> Vec<[[f64; 3]; 2]> {
    use solidcore::topology::edge;
    let (k, mut brep) = common::kernel_copy(b);
    let mut out = Vec::new();
    for &e in &brep.edge_list().to_vec() {
        if edge::faces(&brep, e, None).unwrap().len() != 1
            || !edge::is_seam(&k, &mut brep, e).unwrap()
        {
            continue;
        }
        let (s, z) = edge::start_end_vertices(&brep, e).unwrap();
        let p = brep.vertex(s.unwrap()).unwrap().point;
        let q = brep.vertex(z.unwrap()).unwrap().point;
        let (lo, hi) = if p.z <= q.z { (p, q) } else { (q, p) };
        out.push([[lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]]);
    }
    out
}

fn assert_seam(b: &Body, from_z: f64, what: &str) {
    let got = seams(b);
    assert_eq!(got.len(), 1, "{what}: {got:?}");
    let want = [[TUBE, 0.0, from_z], [TUBE, 0.0, 75.0]];
    for (p, w) in got[0].iter().zip(&want) {
        for (a, c) in p.iter().zip(w) {
            assert!((a - c).abs() <= 1e-9, "{what}: {got:?}");
        }
    }
}

/// #19505: the round built with the tube's seam turned off its edge leaves the seam on the
/// ruling it was on (x = 10, y = 0), from the tube's top down to the round's rail on the tube.
#[test]
fn a_fin_top_round_built_off_the_tube_s_seam_leaves_the_seam_on_its_ruling() {
    fixes();
    let b = tube_with_fin(-0.62);
    assert_seam(&b, FIN_TOP, "the input");
    blend(
        &b,
        Blend::Round,
        &[fin_top_edge(&b, -0.62)],
        &[1.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_seam(&b, FIN_TOP + 1.0, "the result");
}

/// The kernel's decision (#19505): the chain is taken off a seam only where the round has no
/// whole section at the seam's vertex. With the fin's side in the seam's plane the contact on
/// the fin's top at the vertex is on the side's top edge at 1 (the seam is turned: the chain
/// is one edge from V to V, the body has as many edges as before, the seam's edge and the
/// vertex it split the fin top's edge at gone, the turned seam's edge and the vertex it splits
/// the tube's bottom arc at made) and inside the fin's top at 0.9; with the fin across the
/// seam it is inside at 1; with the fin elsewhere the chain has no seam's vertex.
#[test]
fn the_chain_is_taken_off_a_seam_only_where_the_round_has_no_whole_section_there() {
    use solidcore::blend::blend_corner::rollover::chain_off_seams;
    use solidcore::topology::edge;
    fixes();
    for (y0, r, turned) in [
        (-0.62, 1.0, true),
        (-0.62, 0.9, false),
        (-0.31, 1.0, false),
        (2.0, 1.0, false),
    ] {
        let b = tube_with_fin(y0);
        let pick = fin_top_edge(&b, y0);
        let (mut k, mut brep) = common::kernel_copy(&b);
        let edges = [brep.edge_list()[pick]];
        let before = brep.edge_list().len();
        let off = chain_off_seams(&mut k, &mut brep, &edges, &[r]).unwrap();
        assert_eq!(off.is_some(), turned, "y0 {y0} r {r}");
        assert_eq!(brep.edge_list().len(), before, "y0 {y0} r {r}");
        let Some(off) = off else {
            continue;
        };
        assert_eq!(off.turned.len(), 1, "y0 {y0} r {r}");
        assert_eq!(off.sizes, vec![r], "y0 {y0} r {r}");
        let [chain] = off.edges.as_slice() else {
            panic!("y0 {y0} r {r}: {:?}", off.edges);
        };
        let (s, z) = edge::start_end_vertices(&brep, *chain).unwrap();
        let mut at: Vec<[f64; 2]> = [s, z]
            .into_iter()
            .map(|v| {
                let p = brep.vertex(v.unwrap()).unwrap().point;
                [p.x, p.y]
            })
            .collect();
        at.sort_by(|a, b| a[1].total_cmp(&b[1]));
        let y1 = y0 + FIN;
        let want = [fin_side(y0, y0 - ROOT).1, fin_side(y1, y1 + ROOT).1];
        for (a, w) in at.iter().zip(&want) {
            assert!(
                (a[0] - w[0]).abs() < 1e-9 && (a[1] - w[1]).abs() < 1e-9,
                "y0 {y0} r {r}: {a:?} {w:?}"
            );
        }
    }
}

/// #19505: a seam turned off the chain and put back leaves the body as it was: valid, its
/// faces and edges as many, its volume the same, its seam on the same ruling between the
/// same ends.
#[test]
fn a_seam_turned_off_the_chain_and_back_leaves_the_body_as_it_was() {
    use solidcore::blend::blend_corner::rollover::chain_off_seams;
    use solidcore::blend::chain_seams::seams_back;
    fixes();
    let b = tube_with_fin(-0.62);
    let volume = b.volume(1e-9).unwrap();
    let pick = fin_top_edge(&b, -0.62);
    let (mut k, mut brep) = common::kernel_copy(&b);
    let edges = [brep.edge_list()[pick]];
    let (faces, edge_count) = (brep.face_list().len(), brep.edge_list().len());
    let off = chain_off_seams(&mut k, &mut brep, &edges, &[1.0])
        .unwrap()
        .unwrap();
    seams_back(&mut k, &mut brep, &off.turned).unwrap();
    assert_eq!(
        (brep.face_list().len(), brep.edge_list().len()),
        (faces, edge_count)
    );
    let back = common::built(|_| Ok(std::mem::take(&mut brep)));
    let report = back.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    // each volume is asked to 1e-9
    assert!((back.volume(1e-9).unwrap() - volume).abs() <= 2e-9);
    assert_seam(&back, FIN_TOP, "turned and back");
}

/// #19505, #38843: the same part a little smaller. The seam's vertex on the chain has no whole
/// section at these sizes either, and the round's rail leaves the fin's top at the seam's section.
/// 0.93 was refused: a short side of the round's cap that stands upright on a face was taken as
/// lying in it. The round is the same closed form as at 1 ([`fin_top_round_volume`]).
#[test]
fn a_fin_top_round_whose_seam_lies_in_the_fin_s_side_builds_below_1_too() {
    fixes();
    for r in [0.92, 0.93, 0.94, 0.97] {
        assert_fin_top_round_rolls_over(-0.62, r);
    }
}

/// SolidCraft #15767 (j4py's repro): a bar 32 long along y whose section in the xz plane is the
/// rectangle x = 0..10, z = 0..7 with its corner (10, 7) rounded R3 (axis x = 7, z = 4), the arc
/// tangent to the wall x = 10 at z = 4; everything below the plane z = 1.9 + 0.11875 y cut away.
/// The flat wall's height above the bottom falls from 4 at y = -16 to 0.2 at y = 16.
fn narrowing_wall() -> Body {
    narrowing_wall_between(0.0, 3.8)
}

/// [`narrowing_wall`] with its cut from height `a` at y = -16 to `b` at y = 16.
fn narrowing_wall_between(a: f64, b: f64) -> Body {
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let v = Vec2::new;
    let section = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: v(7.0, -4.0),
                    radius: 3.0,
                    start: -PI / 2.0,
                    sweep: PI / 2.0,
                },
                Seg2::Line {
                    a: v(10.0, -4.0),
                    b: v(10.0, 0.0),
                },
                Seg2::Line {
                    a: v(10.0, 0.0),
                    b: v(0.0, 0.0),
                },
                Seg2::Line {
                    a: v(0.0, 0.0),
                    b: v(0.0, -7.0),
                },
                Seg2::Line {
                    a: v(0.0, -7.0),
                    b: v(7.0, -7.0),
                },
            ],
        },
        holes: vec![],
    };
    let bar = extrude_planar_regions(&Plane::XZ, &[section], -16.0, 16.0).unwrap();
    let below = Region2 {
        outer: Loop2::polygon(&[v(-16.0, a), v(-16.0, -2.0), v(16.0, -2.0), v(16.0, b)]),
        holes: vec![],
    };
    let cutter = extrude_planar_regions(&Plane::YZ, &[below], -20.0, 20.0).unwrap();
    boolean(bar, cutter, BooleanOp::Subtract).unwrap().unwrap()
}

/// The slope of [`narrowing_wall`]'s cut, and `q = sqrt(1 + s^2)`: a point `d` above the cut
/// plane, along its normal `(0, -s, 1) / q`, stands `d q` above it vertically.
const SLOPE: f64 = 0.11875;

fn slope_q() -> f64 {
    (1.0 + SLOPE * SLOPE).sqrt()
}

/// [`narrowing_wall`]'s volume: the section's area `70 - 9 (1 - pi / 4)` times 32, less the cut
/// away below the plane, whose mean height over the bar is 1.9 (the plane is 1.9 high at
/// y = 0, and odd in y about it), over the bar's x = 0..10 and 32 length: `10 * 1.9 * 32`.
fn narrowing_wall_volume() -> f64 {
    32.0 * (70.0 - 9.0 * (1.0 - PI / 4.0)) - 10.0 * 1.9 * 32.0
}

/// The round `r`'s two vertices on the end face y = 16 of [`narrowing_wall`], in closed form.
/// The cut's normal `(0, -s, 1) / q` and the wall's `(-1, 0, 0)` are square, and the cylinder's
/// axis is x = 7, z = 4, radius 3, so a ball of radius r touching the cut and the cylinder from
/// inside has its centre `r q` above the plane vertically and `3 - r` from the axis.
/// - On the cylinder: the corner's section in the end face y = 16, its centre at
///   `z = 3.8 + r q` (the cut is 3.8 high there), `x = 7 + sqrt((3 - r)^2 - (z - 4)^2)`; its
///   contact is the axis's point plus `3 / (3 - r)` of the way to the centre.
/// - On the cut: the round's section square to its edge through the edge's end (10, 16, 3.8),
///   whose centre lies `s r / q` back along y; its contact is the centre's foot on the plane,
///   at (x, 16, 3.8).
fn end_vertices(r: f64) -> [[f64; 3]; 2] {
    end_vertices_between(0.0, 3.8, r)
}

/// [`end_vertices`] for [`narrowing_wall_between`]`(a, b)`: its cut has slope
/// `s = (b - a) / 32` and is `c + s y` high, `c = a + 16 s` (1.9 and 0.11875 for
/// [`narrowing_wall`]), and `b` at the end face.
fn end_vertices_between(a: f64, b: f64, r: f64) -> [[f64; 3]; 2] {
    let s = (b - a) / 32.0;
    let c = a + 16.0 * s;
    let q = (1.0 + s * s).sqrt();
    let x_at = |z: f64| 7.0 + (det::powi(3.0 - r, 2) - det::powi(z - 4.0, 2)).sqrt();
    let zc = b + q * r;
    let xc = x_at(zc);
    let f = 3.0 / (3.0 - r);
    let on_cylinder = [7.0 + f * (xc - 7.0), 16.0, 4.0 + f * (zc - 4.0)];
    let yb = 16.0 - s * r / q;
    let zb = c + s * yb + q * r;
    let on_cut = [x_at(zb), 16.0, b];
    [on_cylinder, on_cut]
}

/// A lower bound on the material the round `r` takes off [`narrowing_wall`]: in each section
/// square to the edge whose wall contact lies on the flat wall (`z <= 4`) and which lies wholly
/// in the bar (`y >= -16`), the round takes `(1 - pi / 4) r^2` (the faces are square). That
/// section through the edge's point at y spans y down to `y - s r / q` and has its wall contact
/// `r / q` above the edge's `1.9 + s y`, so y runs from `-16 + s r / q` to `(2.1 - r / q) / s`;
/// along the edge that is `q` times as long (Cavalieri over the parallel sections).
fn flat_wall_removal(r: f64) -> f64 {
    flat_wall_removal_between(0.0, 3.8, r)
}

/// [`flat_wall_removal`] for [`narrowing_wall_between`]`(a, b)` (its cut as in
/// [`end_vertices_between`]): y runs from `-16 + s r / q` to `(4 - c - r / q) / s`.
fn flat_wall_removal_between(a: f64, b: f64, r: f64) -> f64 {
    let s = (b - a) / 32.0;
    let c = a + 16.0 * s;
    let q = (1.0 + s * s).sqrt();
    let from = -16.0 + s * r / q;
    let to = (4.0 - c - r / q) / s;
    (1.0 - PI / 4.0) * r * r * q * (to - from)
}

/// The distance from `want` to the nearest vertex of `b`.
fn nearest_vertex(b: &Body, want: [f64; 3]) -> f64 {
    let (_, brep) = common::kernel_copy(b);
    brep.vertex_list()
        .iter()
        .map(|&v| {
            let p = solidcore::topology::vertex::point(&brep, v).unwrap();
            (det::powi(p.x - want[0], 2)
                + det::powi(p.y - want[1], 2)
                + det::powi(p.z - want[2], 2))
            .sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

/// SolidCraft #15767 (j4py's repro): the round of the edge between the sloped cut and the wall
/// x = 10. Its contact on the wall stands `r q` above the cut vertically, and the flat wall is
/// lower than that from y = (2.1 - r q) / s on (9.204 for r = 1), so from there its contact
/// line runs on the R3 cylinder across the smooth edge at z = 4, partway along the round's
/// edge. It rolls over (before the fix: refused as too large at 0.1914, the rail leaving the
/// wall). The round's end vertices are the closed-form ones ([`end_vertices`]) and it takes at
/// least the flat wall's part ([`flat_wall_removal`]).
#[test]
fn a_round_whose_wall_contact_crosses_a_tangent_edge_partway_rolls_onto_the_cylinder() {
    fixes();
    for r in [0.5, 1.0, 1.5] {
        let b = narrowing_wall();
        let v0 = b.volume(1e-9).unwrap();
        let want = narrowing_wall_volume();
        assert!((v0 - want).abs() <= 1e-9 * want, "{v0} against {want}");
        let e = edge_at(&b, [10.0, 0.0, 1.9]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let (_, brep) = common::kernel_copy(&b);
        let points: Vec<[f64; 3]> = brep
            .vertex_list()
            .iter()
            .map(|&v| {
                let p = solidcore::topology::vertex::point(&brep, v).unwrap();
                [p.x, p.y, p.z]
            })
            .collect();
        for want in end_vertices(r) {
            let near = points
                .iter()
                .map(|p| {
                    (det::powi(p[0] - want[0], 2)
                        + det::powi(p[1] - want[1], 2)
                        + det::powi(p[2] - want[2], 2))
                    .sqrt()
                })
                .fold(f64::INFINITY, f64::min);
            assert!(near <= 1e-6, "r {r}: no vertex at {want:?} ({near})");
        }
        let taken = v0 - b.volume(1e-9).unwrap();
        let least = flat_wall_removal(r);
        assert!(taken > least, "r {r}: takes {taken}, at least {least}");
    }
}

/// The fit margin: a thousand of the edge's tolerance, 1e-5.
const NARROWING_FIT_MARGIN: f64 = 1000.0 * 1e-5;

/// SolidCraft #15767 (review of #20757): the app-built [`narrowing_wall`] rounded wider than
/// its R3 cylinder. The rail leaves the wall across the smooth edge onto the cylinder at the
/// end face's side edge, but no ball of radius r > 3 touches the convex cylinder there from the
/// round's side: the cylinder's offset by the ball, `1 - r / 3` times its motion around it,
/// folds back. So the rail does not roll over there, and the round stays refused as on main,
/// naming the radius on the wall of
/// [`a_round_whose_rolled_rail_cannot_be_rolled_is_refused_naming_the_radius_on_the_wall`] with
/// the same derivation and allowance (the app body's edge has the same length; measured: 4.5e-16
/// from the test body's size at r 3.5). Before the fold test, r 3.5 rolled over and failed to
/// build the round's side intersection (a bare `BlendFailed`).
#[test]
fn the_app_built_narrowing_wall_wider_than_its_cylinder_stays_refused_naming_the_radius_on_the_wall(
) {
    fixes();
    let q = slope_q();
    let want = 0.2 * q - NARROWING_FIT_MARGIN + 2e-9 * 32.0 * q * SLOPE;
    for r in [3.25, 3.5, 3.75] {
        let b = Body::from_smb(
            include_bytes!("data/issue_15767_narrowing_wall_from_the_app.smb").to_vec(),
            false,
        )
        .unwrap();
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [10.0, 0.0, 1.9]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge { size, why, .. }) => {
                assert_eq!(why, Some(RoomReason::RailLeavesFace), "r {r}");
                assert!((size - want).abs() <= 1e-12, "r {r}: {size} against {want}");
            }
            Err(err) => panic!("r {r}: {err:?}"),
            Ok(_) => panic!("r {r}: built"),
        }
        assert_eq!(b.volume(1e-9).unwrap().to_bits(), before.to_bits(), "r {r}");
    }
}

/// SolidCraft #15767: a round of [`narrowing_wall`] whose rail, rolled onto the R3 cylinder,
/// cannot be rolled (the rollover recovery fails: from r 2 on, past the largest radius
/// `3.2 q / (1 + q)` = 1.605601 at which the ball, square to the edge at its end y = 16, still
/// touches the cylinder short of its edge x = 7, z = 7 onto the top) stays refused as too large
/// (with the fix's rollover alone, r 2 to 3.5 failed instead), naming the largest radius at
/// which its rail stays on the wall: the ball touching the wall's top edge z = 4 and the cut, in
/// the section square to the edge through its end (10, 16, 3.8). Its centre is r from the wall
/// at z = 4 and that section's plane `(y - 16) + s (z - 3.8) = 0` puts it at y = 16 - 0.2 s,
/// where the cut is `1.9 + s y` high: `(4 - 1.9 - s y) / q = (0.2 + 0.2 s^2) / q = 0.2 q`. Less
/// the fit margin, as on main (0.1914), plus the search's inset (below). The named size builds.
#[test]
fn a_round_whose_rolled_rail_cannot_be_rolled_is_refused_naming_the_radius_on_the_wall() {
    fixes();
    // The search (`largest_size_on_its_faces`) keeps the ball's centre inside the rounded
    // edge's ends by `1e-9 (1 + length)` of its parameter. That interval is [0, 1], so 2e-9 of
    // it. The edge is 32 q long, so that is 2e-9 * 32 q along it, and the limiting radius
    // `(2.1 - s y) q` falls by s per unit along it (y runs 1 / q per unit). The inset raises
    // the size by 2e-9 * 32 q s = 7.653e-9 (measured: 2.4e-14 off it).
    let q = slope_q();
    let want = 0.2 * q - NARROWING_FIT_MARGIN + 2e-9 * 32.0 * q * SLOPE;
    for r in [2.0, 2.5, 3.0, 3.5, 5.0] {
        let b = narrowing_wall();
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [10.0, 0.0, 1.9]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge { size, why, .. }) => {
                assert_eq!(why, Some(RoomReason::RailLeavesFace), "r {r}");
                // The allowance, term by term:
                // - the golden-section bracket: 2 / 32 of the side edge's [0, 1] after 32
                //   samples, times 0.618^60 = 2.9e-13 after 60 steps, along 32 q at rate s:
                //   (2 / 32) 2.9e-13 * 32 * q * s = 7e-14;
                // - the centre's drop onto the rounded edge, to 1e-12 (EFF_ZERO) of distance,
                //   at rate s: 1.2e-13;
                // - rounding of the sizes near 0.2 through about 64 operations on coordinates
                //   up to 16: 64 * 2.2e-16 * 16 = 2.3e-13.
                // Together 4.2e-13; allowed 1e-12.
                assert!((size - want).abs() <= 1e-12, "r {r}: {size} against {want}");
            }
            Err(err) => panic!("r {r}: {err:?}"),
            Ok(_) => panic!("r {r}: built"),
        }
        assert_eq!(b.volume(1e-9).unwrap().to_bits(), before.to_bits(), "r {r}");
    }
    let b = narrowing_wall();
    let e = edge_at(&b, [10.0, 0.0, 1.9]);
    blend(&b, Blend::Round, &[e], &[want], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// SolidCraft #15767 (review of #20757): a round of [`narrowing_wall_between`] whose rail,
/// rolled onto the R3 cylinder, nearly reaches the cylinder's far edge onto the top at the end
/// face: the cut is only 0.01 under the wall's top at y = 16, so the ball of radius 1.5 nearly
/// fills the end face's 3.01 between the cut and the top. Its end rib on the face turns through
/// more than a half turn, so the chord between the rib's ends heads against the rib's start;
/// the rib is traced from its start into the round's surface. It builds, valid; its end
/// vertices are the closed-form ones ([`end_vertices_between`]) and it takes at least the flat
/// wall's part ([`flat_wall_removal_between`]). Main refused these as too large at 5.9e-5, the
/// rail leaving the 0.01-high wall.
#[test]
fn a_round_nearly_filling_its_end_face_builds_its_end_rib_through_more_than_a_half_turn() {
    fixes();
    let (a, cut_b) = (0.5, 3.99);
    for r in [0.1, 1.0, 1.5] {
        let b = narrowing_wall_between(a, cut_b);
        let v0 = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [10.0, 0.0, 0.5 * (a + cut_b)]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        for want in end_vertices_between(a, cut_b, r) {
            let near = nearest_vertex(&b, want);
            assert!(near <= 1e-6, "r {r}: no vertex at {want:?} ({near})");
        }
        let taken = v0 - b.volume(1e-9).unwrap();
        let least = flat_wall_removal_between(a, cut_b, r);
        assert!(taken > least, "r {r}: takes {taken}, at least {least}");
    }
}

/// SolidCraft #15767 (review of #20757): [`narrowing_wall`] as SolidCraft builds it
/// (`data/issue_15767_narrowing_wall_from_the_app.smb`: the same solid, its volume the closed
/// form, with other entity order, plane parametrisations and edge tolerances). The roll-over
/// splits the round into the rolled piece and the piece after it, joined by a cross section.
/// The section's use on the rolled piece had no UV curve of its own and read the other piece's,
/// on another surface, so the rolled piece's face capped the section with iso lines of its own
/// domain; here that cap ran down the domain's boundary to y = -0.9 and the result was not a
/// closed solid (main refused these as too large at 0.2). The section is dropped onto the
/// rolled piece: each builds, valid, with the closed-form end vertices ([`end_vertices`]),
/// taking at least the flat wall's part ([`flat_wall_removal`]).
#[test]
fn the_app_built_narrowing_wall_rounds_with_the_section_on_the_rolled_piece() {
    fixes();
    let bytes = include_bytes!("data/issue_15767_narrowing_wall_from_the_app.smb");
    for r in [0.25, 0.5, 1.0] {
        let b = Body::from_smb(bytes.to_vec(), false).unwrap();
        let v0 = b.volume(1e-9).unwrap();
        let want = narrowing_wall_volume();
        assert!((v0 - want).abs() <= 1e-9 * want, "{v0} against {want}");
        let e = edge_at(&b, [10.0, 0.0, 1.9]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        for want in end_vertices(r) {
            let near = nearest_vertex(&b, want);
            assert!(near <= 1e-6, "r {r}: no vertex at {want:?} ({near})");
        }
        let taken = v0 - b.volume(1e-9).unwrap();
        let least = flat_wall_removal(r);
        assert!(taken > least, "r {r}: takes {taken}, at least {least}");
    }
}

/// SolidCraft #15767 (review of #20757): a round of [`narrowing_wall_between`]`(a, b)` whose
/// rail crosses the wall's top edge z = 4 so near the end face y = 16 that its roll-over does
/// not lie wholly before the end face. The end face's wall is `h = 4 - b` high. In the band
/// `h / q < r < h q` the rail passes the side edge's top P = (10, 16, 4), yet the ball of the
/// round touching the cut at its end on the end face still touches the flat wall below z = 4:
/// the section square to the edge through the rail's roll-over point meets the cut past the end
/// face. The round's two pieces would then part along a seam that crosses the end face, the
/// rolled piece three-sided, which the corner does not build. It stays refused as on main,
/// naming the radius at which the rail reaches P: the ball touching the wall at P has its centre
/// at (10 - rho, 16, 4), whose distance to the cut is `h / q` whatever rho, so `rho = h / q`.
/// That root is bisected until its bracket is under `1e-12 (1 + r)` (`ball_touching_on`), and
/// the distances near 4 carry rounding under 1e-14. A round a fiftieth smaller builds.
#[test]
fn a_round_whose_roll_over_crosses_the_end_face_stays_refused_naming_the_radius_reaching_its_side_edge(
) {
    fixes();
    for (a, cut_b, r) in [
        (0.0_f64, 3.8_f64, 0.2_f64),
        (0.0, 3.0, 1.0),
        (0.0, 3.95, 0.05),
        (1.0, 3.9, 0.1),
        (0.0, 2.0, 2.0),
        (2.0, 3.6, 0.4),
    ] {
        let s = (cut_b - a) / 32.0;
        let q = (1.0 + s * s).sqrt();
        let want = (4.0 - cut_b) / q;
        assert!(
            want < r && r < (4.0 - cut_b) * q,
            "({a}, {cut_b}) r {r}: not in the band"
        );
        let b = narrowing_wall_between(a, cut_b);
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [10.0, 0.0, 0.5 * (a + cut_b)]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge { size, why, .. }) => {
                assert_eq!(why, None, "({a}, {cut_b}) r {r}");
                let allowed = 1e-12 * (1.0 + r) + 1e-14;
                assert!(
                    (size - want).abs() <= allowed,
                    "({a}, {cut_b}) r {r}: {size} against {want}"
                );
            }
            Err(err) => panic!("({a}, {cut_b}) r {r}: {err:?}"),
            Ok(_) => panic!("({a}, {cut_b}) r {r}: built"),
        }
        assert_eq!(b.volume(1e-9).unwrap().to_bits(), before.to_bits());
        let smaller = narrowing_wall_between(a, cut_b);
        let e = edge_at(&smaller, [10.0, 0.0, 0.5 * (a + cut_b)]);
        blend(
            &smaller,
            Blend::Round,
            &[e],
            &[0.98 * want],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|err| panic!("({a}, {cut_b}) {}: {err:?}", 0.98 * want));
        let report = smaller.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "({a}, {cut_b}): {report}");
    }
}

/// Tangent-chain round rolling wholly over a 0.1 mm narrow face onto the smooth round beyond,
/// with trimmed rails terminating on the chain's end faces and Join seams.
#[test]
fn a_tangent_chain_round_rolls_over_a_narrow_face_onto_the_smooth_face_beyond() {
    fixes();
    let b = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 6.0]).unwrap();
    let corner = edge_at(&b, [20.0, 0.0, 3.0]);
    blend(&b, Blend::Round, &[corner], &[8.0], &[], Corners::Filled).unwrap();

    let d = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
    let bottom_chain = [
        edge_at(&b, [6.0, 0.0, 0.0]),
        edge_at(&b, [12.0 + d, 8.0 - d, 0.0]),
        edge_at(&b, [20.0, 14.0, 0.0]),
    ];
    // Leaves a 0.1 mm vertical strip (z = 5.9..6.0) smoothly tangent to the R 5.9 round.
    blend(
        &b,
        Blend::Round,
        &bottom_chain,
        &[5.9],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let before = b.volume(1e-9).unwrap();

    let top_chain = [
        edge_at(&b, [6.0, 0.0, 6.0]),
        edge_at(&b, [12.0 + d, 8.0 - d, 6.0]),
        edge_at(&b, [20.0, 14.0, 6.0]),
    ];
    blend(&b, Blend::Round, &top_chain, &[1.0], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("tangent-chain rollover failed: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let after = b.volume(1e-9).unwrap();
    assert!(
        after < before,
        "expected material removal: {after} < {before}"
    );
}

/// The closed outline through `corners` (in order), each corner `i` of `rounds` rounded by an arc
/// of its radius tangent to both sides, as a sketch's corner fillet makes it: the arc's ends lie
/// `r / tan(a / 2)` from the corner along each side (`a` the angle between the sides), its
/// centre `r / sin(a / 2)` from the corner on the bisector.
fn rounded_outline(corners: &[[f64; 2]], rounds: &[(usize, f64)]) -> Loop2 {
    use solidcore_record::{Loop2, Seg2, Vec2};
    let n = corners.len();
    let at = |i: usize| {
        let [x, y] = corners[i % n];
        Vec2::new(x, y)
    };
    let unit = |a: Vec2, b: Vec2| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l = dx.hypot(dy);
        (dx / l, dy / l)
    };
    // each corner's arc ends (before, after) and the arc, or the corner itself twice
    let ends: Vec<(Vec2, Vec2, Option<Seg2>)> = (0..n)
        .map(|i| {
            let p = at(i);
            let Some(&(_, r)) = rounds.iter().find(|&&(c, _)| c == i) else {
                return (p, p, None);
            };
            let (ax, ay) = unit(p, at(i + n - 1));
            let (bx, by) = unit(p, at(i + 1));
            let half = 0.5 * (ax * bx + ay * by).clamp(-1.0, 1.0).acos();
            let t = r / half.tan();
            let (mx, my) = unit(Vec2::new(0.0, 0.0), Vec2::new(ax + bx, ay + by));
            let c = Vec2::new(p.x + mx * r / half.sin(), p.y + my * r / half.sin());
            let t0 = Vec2::new(p.x + ax * t, p.y + ay * t);
            let t1 = Vec2::new(p.x + bx * t, p.y + by * t);
            let start = (t0.y - c.y).atan2(t0.x - c.x);
            let end = (t1.y - c.y).atan2(t1.x - c.x);
            let mut sweep = end - start;
            if sweep > PI {
                sweep -= 2.0 * PI;
            } else if sweep < -PI {
                sweep += 2.0 * PI;
            }
            (
                t0,
                t1,
                Some(Seg2::Arc {
                    center: c,
                    radius: r,
                    start,
                    sweep,
                }),
            )
        })
        .collect();
    let mut segs = Vec::new();
    for i in 0..n {
        let (_, out, _) = ends[i];
        let (into, _, _) = ends[(i + 1) % n];
        segs.push(Seg2::Line { a: out, b: into });
        if let Some(arc) = ends[(i + 1) % n].2 {
            segs.push(arc);
        }
    }
    Loop2 { segs }
}

/// #26014: two six-sided outlines with rounded corners, one on the front plane (x, -z) and one
/// on the right plane (y, z), each extruded 120 symmetric and intersected. A 2 mm round along
/// the tangent chain of the corner edge at (30.6, 21.2, 85), where the front's side meets the
/// side outline's r 100 round, builds: the faces beside the chain are far wider than 2 mm. On a
/// short edge of the chain near z 8 the ball's contact lies a hair past the smooth edge of an
/// r 12 round, on that round's extension, and the next edge's contact crosses back onto the
/// round: rolling that edge's rail onto the face beyond was proposed and then refused.
///
/// The round takes `r^2 (cot(a / 2) - (pi - a) / 2)` per unit length where its faces meet at
/// the angle `a`. The front's faces lean at most atan(5 / 18) = 15.5 deg off the vertical and
/// the side's at most atan(4 / 18) = 12.5 deg, each about a horizontal line square to the
/// other's, so their normals' dot is at most sin 15.5 deg sin 12.5 deg = 0.058 and `a` is
/// within 3.3 deg of a right angle: 0.749 to 0.982 mm^2 per mm at r 2. The removed volume lies
/// within those over the chain's length, the lower one less 10 %: where the chain bends round an
/// r 12 round the section, within r of the edge, sweeps up to r / 12 less than its length, and
/// at the side outline's narrow tip the round has less to take.
#[test]
fn a_tangent_chain_round_beside_wide_faces_builds() {
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_ops::tangent_chain;
    use solidcore_record::{Plane, Region2, Vec3};
    fixes();
    let front = Region2 {
        outer: rounded_outline(
            &[
                [34.0, 12.0],
                [39.0, -6.0],
                [32.0, -42.0],
                [29.0, -125.0],
                [47.0, -229.0],
                [-34.0, 12.0],
            ],
            &[(1, 12.0), (2, 80.0)],
        ),
        holes: vec![],
    };
    let side = Region2 {
        outer: rounded_outline(
            &[
                [-27.0, -12.0],
                [22.5, 125.0],
                [21.0, 85.0],
                [24.0, 42.0],
                [31.0, 6.0],
                [27.0, -12.0],
            ],
            &[(2, 100.0), (3, 60.0), (4, 12.0)],
        ),
        holes: vec![],
    };
    let xz = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, -1.0),
    };
    let yz = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let front = extrude_planar_regions(&xz, &[front], -60.0, 60.0).unwrap();
    let side = extrude_planar_regions(&yz, &[side], -60.0, 60.0).unwrap();
    let b = boolean(front, side, BooleanOp::Intersect).unwrap().unwrap();
    let before = b.volume(1e-9).unwrap();
    // the issue's pick, a little off the edge, snapped to the nearest edge as the app snaps it
    let pick = {
        use solidcore::query::api_queries::edge_closest_point;
        let (k, brep) = common::kernel_copy(&b);
        let q = solidcore::Vec3::new(30.6, 21.2, 85.0);
        let distance = |&e| {
            edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
        };
        let edges = brep.edge_list();
        let nearest = (0..edges.len())
            .min_by(|&i, &j| distance(&edges[i]).total_cmp(&distance(&edges[j])))
            .unwrap();
        assert!(distance(&edges[nearest]) < 0.5);
        nearest
    };
    let chain = tangent_chain(&b, None, &[pick], &[], 2.0 * PI / 180.0)
        .unwrap()
        .members;
    let order = b.own_order();
    let length: f64 = chain
        .iter()
        .map(|&e| b.edge_length(&order, e, 1e-9).unwrap())
        .sum();
    let r = 2.0;
    blend(&b, Blend::Round, &chain, &[r], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("the 2 mm round on the chain {chain:?}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let removed = before - b.volume(1e-9).unwrap();
    assert!(
        0.9 * 0.749 * length < removed && removed < 0.982 * length,
        "removed {removed} along {length}"
    );
}

/// A 40 x 70 x 25 plate with a chamfered back corner, a bevel along its back edge and three
/// rounds, whose top edges then make one smooth chain (solidcraft#20018).
struct ChainPlate {
    /// The chamfered corner's setbacks, along x and along y.
    corner: [f64; 2],
    /// The bevel's setbacks, along the top and down the back wall.
    bevel: [f64; 2],
    /// The radii of the round between the top and the bevel, of the one between the side wall
    /// and the chamfer's face, and of the one between that face and the back wall.
    rounds: [f64; 3],
}

impl ChainPlate {
    /// The plate, its features made one after another.
    fn body(&self) -> Body {
        use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
        use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
        let [corner_x, corner_y] = self.corner;
        let [bevel_in, bevel_down] = self.bevel;
        let [top, side, back] = self.rounds;
        let outline = [
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 70.0 - corner_y, 0.0],
            [40.0 - corner_x, 70.0, 0.0],
            [0.0, 70.0, 0.0],
        ];
        let lines: Vec<Curve> = (0..outline.len())
            .map(|i| Curve::Line {
                start: outline[i],
                end: outline[(i + 1) % outline.len()],
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let b = extrude(&lines, up, 25.0, 0.0, DraftCorner::default(), true).unwrap();
        let edge = edge_at(&b, [5.0, 70.0, 25.0]);
        let down = ChamferSecond::Distance(bevel_down);
        chamfer_sides_facing(&b, &[edge], bevel_in, down, up).unwrap();
        for (at, r) in [
            ([5.0, 70.0 - bevel_in, 25.0], top),
            ([40.0 - corner_x, 70.0, 5.0], back),
            ([40.0, 70.0 - corner_y, 5.0], side),
        ] {
            let edge = edge_at(&b, at);
            blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
        }
        b
    }
}

/// The volume a round of radius `radius` takes off the convex chain of `plate`, from exact
/// geometry alone.
///
/// Growing the radius by dr moves the ball's centre by c' in its normal plane, and its contacts
/// stay on the two faces (outward unit normals n1, n2, an angle 2h apart), so c'.n1 = c'.n2 = -1
/// and c' = -m / cos h, m the unit bisector. The round's point c + r n, at the angle a from m,
/// moves in by cos a / cos h - 1. The round's area element is r (1 - r k.n) da ds, ds along the
/// centre's path and k that path's curvature vector, so over a in [-h, h]
///
///   dV/dr = integral of [2 r (tan h - h) - r^2 (k.m) (h / cos h - sin h)] ds.
///
/// The centre's path is the outline moved in by r (side wall, its round, chamfer face, the
/// other round, back wall), at the height of the top moved down by r (flat, round, bevel).
/// Both integrals are Gauss's, the path's between its breaks, where it is smooth.
fn chain_round_volume(plate: &ChainPlate, radius: f64) -> f64 {
    const PANELS: u32 = 16;
    // the integral of `f` over [a, b]: each panel by Gauss's three points, all inside the panel
    fn integral(a: f64, b: f64, f: &dyn Fn(f64) -> f64) -> f64 {
        let half = (b - a) / f64::from(2 * PANELS);
        let reach = half * 0.6_f64.sqrt();
        (0..PANELS)
            .map(|i| {
                let middle = a + half * f64::from(2 * i + 1);
                half * (5.0 * f(middle - reach) + 8.0 * f(middle) + 5.0 * f(middle + reach)) / 9.0
            })
            .sum()
    }
    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    let [corner_x, corner_y] = plate.corner;
    let [bevel_in, bevel_down] = plate.bevel;
    let [top, side, back] = plate.rounds;
    // the chamfer face's normal from the side wall's, and the bevel's from the top's
    let chamfer = det::atan2(corner_x, corner_y);
    let bevel = det::atan2(bevel_down, bevel_in);
    // where the top's round leaves the top, the side's the side wall, the back's the back wall
    let top_end = 70.0 - bevel_in - top * det::tan(bevel / 2.0);
    let side_end = 70.0 - corner_y - side * det::tan(chamfer / 2.0);
    let back_end = 40.0 - corner_x - back * det::tan((PI / 2.0 - chamfer) / 2.0);
    let rate = |r: f64| {
        // the integrand at the outline's point `p`, `d` and `dd` its derivatives, `angle` its normal's
        let at = |p: [f64; 2], d: [f64; 2], dd: [f64; 2], angle: f64| {
            let q = p[1] - top_end;
            let reach = top - r;
            let (slope, bend, n2) = if q <= 0.0 {
                (0.0, 0.0, [0.0, 0.0, 1.0])
            } else if q < reach * det::sin(bevel) {
                let z = (reach * reach - q * q).sqrt();
                (
                    -q / z,
                    -reach * reach / (z * z * z),
                    [0.0, q / reach, z / reach],
                )
            } else {
                (
                    -det::tan(bevel),
                    0.0,
                    [0.0, det::sin(bevel), det::cos(bevel)],
                )
            };
            let first = [d[0], d[1], slope * d[1]];
            let second = [dd[0], dd[1], bend * d[1] * d[1] + slope * dd[1]];
            let speed = dot(first, first).sqrt();
            let along = dot(second, first) / (speed * speed);
            let n1 = [det::cos(angle), det::sin(angle), 0.0];
            let half = det::acos(dot(n1, n2)) / 2.0;
            let k_m: f64 = (0..3)
                .map(|i| (second[i] - along * first[i]) * (n1[i] + n2[i]))
                .sum::<f64>()
                / (speed * speed * 2.0 * det::cos(half));
            speed
                * (2.0 * r * (det::tan(half) - half)
                    - r * r * k_m * (half / det::cos(half) - det::sin(half)))
        };
        let breaks = [top_end, top_end + (top - r) * det::sin(bevel)];
        // a straight run from `from` at the normal's `angle`, `length` long
        let line = |from: [f64; 2], angle: f64, length: f64| {
            let d = [-det::sin(angle), det::cos(angle)];
            let mut cuts = vec![0.0, length];
            cuts.extend(
                breaks
                    .iter()
                    .map(|y| (y - from[1]) / d[1])
                    .filter(|u| *u > 0.0 && *u < length),
            );
            cuts.sort_by(f64::total_cmp);
            let f = |u: f64| at([from[0] + u * d[0], from[1] + u * d[1]], d, [0.0; 2], angle);
            cuts.windows(2)
                .map(|w| integral(w[0], w[1], &f))
                .sum::<f64>()
        };
        // a round of the outline about `centre`, its normal turning from `a` to `b`
        let arc = |centre: [f64; 2], reach: f64, a: f64, b: f64| {
            let mut cuts = vec![a, b];
            cuts.extend(
                breaks
                    .iter()
                    .map(|y| (y - centre[1]) / reach)
                    .filter(|s| s.abs() < 1.0)
                    .map(det::asin)
                    .filter(|u| *u > a && *u < b),
            );
            cuts.sort_by(f64::total_cmp);
            let f = |u: f64| {
                let (c, s) = (reach * det::cos(u), reach * det::sin(u));
                at([centre[0] + c, centre[1] + s], [-s, c], [-c, -s], u)
            };
            cuts.windows(2)
                .map(|w| integral(w[0], w[1], &f))
                .sum::<f64>()
        };
        let on = |centre: [f64; 2], reach: f64| {
            [
                centre[0] + reach * det::cos(chamfer),
                centre[1] + reach * det::sin(chamfer),
            ]
        };
        let (side_centre, back_centre) = ([40.0 - side, side_end], [back_end, 70.0 - back]);
        let (from, to) = (on(side_centre, side - r), on(back_centre, back - r));
        line([40.0 - r, 0.0], 0.0, side_end)
            + arc(side_centre, side - r, 0.0, chamfer)
            + line(from, chamfer, det::hypot(to[0] - from[0], to[1] - from[1]))
            + arc(back_centre, back - r, chamfer, PI / 2.0)
            + line([back_end, 70.0 - r], PI / 2.0, back_end)
    };
    // past this radius the side's round, moved in, ends before the top's round starts: the ball
    // then rolls from the chamfer's face and the flat top onto the top's round, and the rate's
    // slope jumps
    let swap = side - (top_end - side_end) / det::sin(chamfer);
    if 0.0 < swap && swap < radius {
        integral(0.0, swap, &rate) + integral(swap, radius, &rate)
    } else {
        integral(0.0, radius, &rate)
    }
}

/// The volumes the case `20018-round-past-a-short-edge-of-its-tangent-chain` and SolidCraft's tests
/// of the same plates state are [`chain_round_volume`]'s.
#[test]
fn the_chain_round_oracle_gives_the_volumes_its_cases_state() {
    let plate = ChainPlate {
        corner: [7.0, 11.0],
        bevel: [8.0, 3.0],
        rounds: [20.0, 25.0, 6.0],
    };
    for (radius, stated) in [
        (1.0, 17.446_114_520),
        (1.199, 25.074_343_053),
        (1.6, 44.628_853_357),
        (2.0, 69.698_360_575),
    ] {
        let removed = chain_round_volume(&plate, radius);
        assert!((removed - stated).abs() < 1e-8, "{radius}: {removed}");
    }
    let removed = chain_round_volume(&ROLLS_OVER_AT_A_JOINT, 4.25);
    assert!((removed - 322.256_694_821).abs() < 1e-8, "{removed}");
}

/// A plate on which a round of 4.25 touches its own face at a joint of its chain and still has to
/// roll onto the next face.
const ROLLS_OVER_AT_A_JOINT: ChainPlate = ChainPlate {
    corner: [7.01, 11.68],
    bevel: [9.36, 2.93],
    rounds: [16.08, 8.22, 6.05],
};

/// solidcraft#20018: a round whose ball touches the same two faces on both sides of a joint. With
/// its crossings placed past the seams it was refused as larger than the faces beside its edges,
/// and was built again with the side at the joint rolled over.
///
/// The body has the plate's 11 faces (top, bottom, four walls, the chamfer's face, the bevel and
/// three rounds) and 8 of the round. The round has a face for each pair of faces the ball touches
/// on its way, and one of those pairs is cut in two. In plan, moved in by
/// r = 4.25, its centre leaves the side wall at y = 56.043, the side's round for the chamfer's
/// face at 58.086, that face for the back's round at 64.876 and that round for the back wall at
/// 65.750; moved down by r, it leaves the flat top for the top's round at 58.182 and that round
/// for the bevel at 61.716. In that order: side wall and top, side's round and top, chamfer's
/// face and top (0.112 long), chamfer's face and top's round, chamfer's face and bevel, back's
/// round and bevel, back wall and bevel. These are 7 pairs.
///
/// The round is made edge by edge along the chain, and the faces of neighbouring edges meet in the
/// plane square to the chain at their joint, or at a seam the ball crosses, where that is near.
/// At two joints the ball has the same pair on both sides of that plane:
/// - side's round and top, which has two faces. The side's round's edge with the flat top ends
///   where the top's round starts, at y = 58.182. Square to the chain there the ball is 15.1
///   degrees round the side's round (8.22 sin 15.1 = 58.182 - 56.043) and stays on this pair to
///   30.97 degrees.
/// - chamfer's face and top's round, which has one: the round of their edge runs on past the joint
///   to the seam. That edge ends where the top's round meets the bevel, at y = 62.986. Square to
///   the chain there the ball's centre is at y = 59.959 and stays on this pair to 61.716.
#[test]
fn a_chain_round_that_has_to_roll_over_at_a_joint_builds() {
    use solidcore_ops::tangent_chain;
    fixes();
    let b = ROLLS_OVER_AT_A_JOINT.body();
    let sharp = b.volume(1e-9).unwrap();
    let pick = edge_at(&b, [40.0, 10.0, 25.0]);
    let chain = tangent_chain(&b, None, &[pick], &[], 2.0 * PI / 180.0)
        .unwrap()
        .members;
    assert_eq!(chain.len(), 7, "{chain:?}");
    blend(&b, Blend::Round, &chain, &[4.25], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("the round on the chain {chain:?}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    // each face's kind, area and centre, made only where the count is wrong
    let faces = || {
        let order = b.to_record().unwrap().1;
        (0..order.faces.len())
            .map(|i| {
                let kind = match b.face_plane_normal(&order, i) {
                    Ok(Some(_)) => "plane",
                    Ok(None) => "curved",
                    Err(_) => "unknown",
                };
                match b.face_centroid(&order, i, 1e-10) {
                    Ok(c) => format!("{i}: {kind}, area {}, centre {:?}\n", c.area, c.centroid),
                    Err(e) => format!("{i}: {kind}, {e:?}\n"),
                }
            })
            .collect::<String>()
    };
    let removed = sharp - b.volume(1e-9).unwrap();
    let expected = chain_round_volume(&ROLLS_OVER_AT_A_JOINT, 4.25);
    assert!(
        (removed - expected).abs() < 1e-6,
        "{removed} against {expected}; the faces:\n{}",
        faces()
    );
    let count = b.counts().unwrap()[0];
    assert_eq!(count, 19, "the faces:\n{}", faces());
}

/// Lone curved-edge round (R = 3 mm) rolling wholly over a 1.5 mm narrow cylindrical band onto
/// the smooth R 8.5 torus beyond, with trimmed rail ends terminating on planar end faces.
#[test]
fn a_lone_curved_round_rolls_over_a_narrow_face_onto_the_smooth_face_beyond() {
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    fixes();
    let v = Vec2::new;
    let sector = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(0.0, 0.0),
                    b: v(12.0, 0.0),
                },
                Seg2::Arc {
                    center: v(0.0, 0.0),
                    radius: 12.0,
                    start: 0.0,
                    sweep: PI / 2.0,
                },
                Seg2::Line {
                    a: v(0.0, 12.0),
                    b: v(0.0, 0.0),
                },
            ],
        },
        holes: vec![],
    };
    let b = extrude_planar_regions(&Plane::XY, &[sector], 0.0, 10.0).unwrap();
    let mid = 12.0 * std::f64::consts::FRAC_1_SQRT_2;
    let bottom_arc = edge_at(&b, [mid, mid, 0.0]);
    // Leaves a 1.5 mm cylindrical strip (z = 8.5..10.0) smoothly tangent to the R 8.5 torus.
    blend(
        &b,
        Blend::Round,
        &[bottom_arc],
        &[8.5],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let before = b.volume(1e-9).unwrap();

    let top_arc = edge_at(&b, [mid, mid, 10.0]);
    blend(&b, Blend::Round, &[top_arc], &[3.0], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("lone curved-edge rollover failed: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let after = b.volume(1e-9).unwrap();
    assert!(
        after < before,
        "expected material removal: {after} < {before}"
    );
}

/// A concave round (r 10) wider than the step's narrow cylinder face rolls on the step's sharp
/// far rim: the stepped cylinder's volume is the closed form (Pappus over the fill region).
#[test]
fn a_round_wider_than_a_step_rolls_on_the_step_s_sharp_rim() {
    fixes();
    let b = boolean(
        make_cylinder([0.0, 0.0, 0.0], 7.0, 10.0).unwrap(),
        make_cylinder([0.0, 0.0, 10.0], 5.5, 20.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let e = edge_at(&b, [5.5, 0.0, 10.0]);
    blend(&b, Blend::Round, &[e], &[10.0], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");

    // The fill's section: the wall r = 5.5 for z 10..zc, the ball's arc (centre (15.5, zc),
    // radius 10, zc = 10 + s, s = sqrt(27.75)) down to the rim (7, 10), the step's top back to
    // the wall. Its first moment about the axis is 84.5 s - 387.5 pi + 775 asin(0.85), and the
    // volume is 2 pi times it.
    let s = 27.75_f64.sqrt();
    let fill = 2.0 * PI * (84.5 * s - 387.5 * PI + 775.0 * 0.85_f64.asin());
    let closed = PI * 49.0 * 10.0 + PI * 30.25 * 20.0 + fill;
    assert!(
        (closed - 3535.251934799158).abs() < 1e-9,
        "closed form {closed}"
    );
    assert!(
        (b.volume(1e-10).unwrap() - 3535.251934799158).abs() < 1e-9,
        "volume {}",
        b.volume(1e-10).unwrap()
    );
}

/// A disc (radius 5, height 5) with a boss (radius 2.5, height 10) on it: a ledge `w` = 2.5 wide.
fn boss_on_a_disc() -> Body {
    boolean(
        make_cylinder([0.0, 0.0, 0.0], 5.0, 5.0).unwrap(),
        make_cylinder([0.0, 0.0, 5.0], 2.5, 10.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap()
}

/// #22150: a round at the boss's foot a little wider than the ledge rolls on the disc's rim, the
/// ball only a few degrees past the ledge (2.2 at r 2.6, 9.6 at r 3, both within the tangency
/// tolerance; 30 at r 5). So it does from the first hair past it (0.002 at r 2.5001, 0.23 at r 2.51:
/// refused before tangency-labs/solidcraft#41435). By Pappus: the ball's centre is `c = 2.5 + r` from the axis and
/// `s = sqrt(r^2 - (r - w)^2)` above the ledge; with `u = c - x`, `u` from `d = r - w` to `r`,
/// the fill is `2 pi ∫ (c - u) (s - sqrt(r^2 - u^2)) du`, which is
/// `2 pi (c w s - s^3 / 6 - c (pi r^2 / 4 - d s / 2 - r^2 asin(d / r) / 2))`, on the disc's
/// `125 pi` and the boss's `62.5 pi`. Upright, and turned a quarter about x and moved.
#[test]
fn a_boss_foot_round_wider_than_its_ledge_rolls_on_the_disc_s_rim() {
    let quarter_about_x_and_moved = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [20.0, -30.0, 7.0, 1.0],
    ];
    // on the foot's circle, away from the seam
    let p = 2.5 * std::f64::consts::FRAC_1_SQRT_2;
    for r in [2.5001_f64, 2.51, 2.6, 3.0, 5.0] {
        let (w, c, d) = (2.5, 2.5 + r, r - 2.5);
        let s = (r * r - d * d).sqrt();
        let below = PI * r * r / 4.0 - d * s / 2.0 - r * r * (d / r).asin() / 2.0;
        let fill = 2.0 * PI * (c * w * s - s * s * s / 6.0 - c * below);
        let closed = 187.5 * PI + fill;
        for moved in [false, true] {
            fixes();
            let b = boss_on_a_disc();
            let at = if moved {
                b.transform(&quarter_about_x_and_moved).unwrap();
                [p + 20.0, -35.0, p + 7.0]
            } else {
                [p, p, 5.0]
            };
            let e = edge_at(&b, at);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("r {r}, moved {moved}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "r {r}, moved {moved}: {report}");
            let volume = b.volume(1e-10).unwrap();
            assert!(
                (volume - closed).abs() < 1e-6,
                "r {r}, moved {moved}: volume {volume}, closed form {closed}"
            );
        }
    }
}

/// #39329: a round at a boss's foot a little wider than the ledge, where the boss's top edge is
/// rounded first and the foot's round reaches past what is left of the wall: it touches the top's
/// round higher up, which leaves its other contact inside the ledge. Beside the wall alone the ball
/// would hang past the disc's rim by a few degrees, and the round was refused.
///
/// With the ledge at z 0, the top's round of `t` has its middle at radius `a = b - t`, `h - t` up,
/// and the ball of `r` its own `r` up, at `q = a + sqrt((r + t)^2 - (r - h + t)^2)` (39 of the
/// disc's 40 for the first part). They touch at `z = h - t + t (r - h + t) / (r + t)`. Below, the
/// part's radius is `q - sqrt(r^2 - (r - z)^2)`, above `a + sqrt(t^2 - (z - h + t)^2)`. The volume
/// is `pi` times the integral of its square, summed here over `z` squared off at each end where
/// the root ends, on the disc's `pi d^2 20`.
#[test]
fn a_boss_foot_round_that_touches_the_top_s_round_rests_on_its_ledge() {
    // Simpson's rule on [0, 1]
    let simpson = |f: &dyn Fn(f64) -> f64| {
        let n = 2000;
        let sum: f64 = (0..=n)
            .map(|i| {
                let weight = match i {
                    0 | 2000 => 1.0,
                    _ if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                weight * f(f64::from(i) / f64::from(n))
            })
            .sum();
        sum / (3.0 * f64::from(n))
    };
    for (d, b, h, t, r) in [
        (40.0_f64, 30.0_f64, 12.0_f64, 9.0_f64, 10.5_f64),
        (20.0, 15.0, 6.0, 4.5, 5.25),
        (50.0, 40.0, 14.0, 10.0, 10.5),
    ] {
        let a = b - t;
        let q = a + ((r + t).powi(2) - (r - h + t).powi(2)).sqrt();
        assert!(
            b + r > d && q < d,
            "the round of {r} is as the comment says"
        );
        let touch = h - t + t * (r - h + t) / (r + t);
        let below = simpson(&|u| {
            let z = touch * u * u;
            (q - (r * r - (r - z).powi(2)).max(0.0).sqrt()).powi(2) * 2.0 * touch * u
        });
        let above = simpson(&|u| {
            let z = h - (h - touch) * u * u;
            (a + (t * t - (z - h + t).powi(2)).max(0.0).sqrt()).powi(2) * 2.0 * (h - touch) * u
        });
        let closed = PI * (d * d * 20.0 + below + above);
        if r == 10.5 && d == 40.0 {
            // what 0.70.0 built
            assert!((closed - 134_161.263).abs() < 1e-3, "{closed}");
        }
        fixes();
        let body = boolean(
            make_cylinder([0.0, 0.0, -20.0], d, 20.0).unwrap(),
            make_cylinder([0.0, 0.0, 0.0], b, h).unwrap(),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        // on the circle, away from the seam
        let p = b * std::f64::consts::FRAC_1_SQRT_2;
        for (z, size) in [(h, t), (0.0, r)] {
            let e = edge_at(&body, [p, p, z]);
            blend(&body, Blend::Round, &[e], &[size], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("disc {d}, round of {size}: {err:?}"));
        }
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "disc {d}: {report}");
        let volume = body.volume(1e-10).unwrap();
        assert!(
            (volume - closed).abs() < 1e-9 * closed,
            "disc {d}: volume {volume}, closed form {closed}"
        );
    }
}

/// The step of [`a_round_wider_than_a_step_rolls_on_the_step_s_sharp_rim`] built from cylinders
/// turned about their axis by every quarter turn, with the lower one also upright or turned over
/// (half a turn about x, its axis down, z still 0..10), so the two seams meet or sit a quarter or
/// half a turn apart. The round rolls on the rim the same way in all 32: the same kinds of faces,
/// the closed-form volume, and every edge within a thousandth (a wrong piece of the closed rim grew
/// its edge's tolerance to the rim's diameter, 14). The fill's seam carries on one of the two
/// cylinders' seams, so it ends at the rim and the top of the fill in 4 vertices when the seams
/// meet; apart, the other seam's end splits one of those circles: 5 vertices and 8 edges. (#3683:
/// the lower one down with the upper one turned half a turn failed with a bare status 1001, the
/// fillet face's loop not closing.)
#[test]
fn a_round_wider_than_a_step_rolls_on_its_rim_however_the_cylinders_turn() {
    let half_turn_about_x = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let quarter_turns_about_z = |q: usize| {
        let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][q];
        [
            [c, -s, 0.0, 0.0],
            [s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    };
    let kinds = |b: &Body| {
        let (record, _) = b.to_record().unwrap();
        let mut kinds: Vec<String> = record
            .faces
            .iter()
            .map(|face| {
                let debug = format!("{:?}", face.surface);
                debug
                    .split(|c: char| !c.is_alphanumeric())
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        kinds.sort();
        kinds
    };
    // on the rim's circle away from every seam, which lie at whole quarter turns
    let pick = 5.5 * std::f64::consts::FRAC_1_SQRT_2;
    let mut upright = None;
    for lower_down in [false, true] {
        for lower_turns in 0..4 {
            for upper_turns in 0..4 {
                fixes();
                let lower = if lower_down {
                    let lower = make_cylinder([0.0, 0.0, -10.0], 7.0, 10.0).unwrap();
                    lower.transform(&half_turn_about_x).unwrap();
                    lower
                } else {
                    make_cylinder([0.0, 0.0, 0.0], 7.0, 10.0).unwrap()
                };
                lower
                    .transform(&quarter_turns_about_z(lower_turns))
                    .unwrap();
                let upper = make_cylinder([0.0, 0.0, 10.0], 5.5, 20.0).unwrap();
                upper
                    .transform(&quarter_turns_about_z(upper_turns))
                    .unwrap();
                let b = boolean(lower, upper, BooleanOp::Union).unwrap().unwrap();
                let e = edge_at(&b, [pick, pick, 10.0]);
                let case = format!(
                    "lower down {lower_down}, lower turned {lower_turns}, upper turned {upper_turns}"
                );
                blend(&b, Blend::Round, &[e], &[10.0], &[], Corners::Filled)
                    .unwrap_or_else(|error| panic!("{case}: {error:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{case}: {report}");
                let volume = b.volume(1e-10).unwrap();
                assert!(
                    (volume - 3535.251934799158).abs() < 1e-9,
                    "{case}: volume {volume}"
                );
                let seams_meet = lower_turns == upper_turns;
                let counts = if seams_meet { [5, 7, 4] } else { [5, 8, 5] };
                assert_eq!(b.counts().unwrap(), counts, "{case}");
                let (record, _) = b.to_record().unwrap();
                let widest = record.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
                assert!(widest < 1e-3, "{case}: an edge's tolerance {widest}");
                let kinds = kinds(&b);
                match &upright {
                    None => upright = Some(kinds),
                    Some(upright) => assert_eq!(&kinds, upright, "{case}"),
                }
            }
        }
    }
}

/// A concave round (r 3) at the foot of a counterbore wider than its floor rolls on the sharp rim
/// of the narrower hole, whose faces are reversed to their surfaces: the hole's volume is the closed
/// form (Pappus over the fill region).
#[test]
fn a_round_wider_than_a_counterbore_floor_rolls_on_the_hole_s_sharp_rim() {
    fixes();
    let (wall, rim, r) = (7.0_f64, 5.5_f64, 3.0_f64);
    let blank = make_cylinder([0.0, 0.0, 0.0], 12.0, 20.0).unwrap();
    let bore = make_cylinder([0.0, 0.0, 10.0], wall, 20.0).unwrap();
    let hole = make_cylinder([0.0, 0.0, -5.0], rim, 30.0).unwrap();
    let b = boolean(
        boolean(blank, bore, BooleanOp::Subtract).unwrap().unwrap(),
        hole,
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let before = b.volume(1e-10).unwrap();
    let on_wall = wall * std::f64::consts::FRAC_1_SQRT_2;
    let e = edge_at(&b, [on_wall, on_wall, 10.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");

    // The fill's section: the floor from the rim to the wall, the wall up to the ball's contact
    // (height s), the ball's arc (centre (wall - r, 10 + s), s^2 + (wall - r - rim)^2 = r^2) down to
    // the rim. Its first moment about the axis is the boundary integral of rho^2 / 2 dz.
    let reach = wall - rim - r;
    let s = (r * r - reach * reach).sqrt();
    let c = wall - r;
    let theta = (s / -reach).atan();
    let arc = 0.5
        * r
        * (c * c * theta.sin()
            + 2.0 * c * r * (theta / 2.0 + (2.0 * theta).sin() / 4.0)
            + r * r * (theta.sin() - theta.sin().powi(3) / 3.0));
    let moment = 0.5 * wall * wall * s - arc;
    let expected = before + 2.0 * PI * moment;
    let v = b.volume(1e-10).unwrap();
    assert!(
        (v - expected).abs() < 1e-9,
        "volume {v}, expected {expected}"
    );
}

/// A concave round (r 3) wider than the strip beside its wall rolls on the strip's sharp rim
/// (w 1.5) onto the cliff: the volume is the L step's plus the closed-form fill.
#[test]
fn a_round_wider_than_a_strip_rolls_on_the_strip_s_sharp_rim() {
    fixes();
    let w = 1.5;
    let r = 3.0;
    let b = step(w);
    let e = edge_at(&b, [0.0, 0.0, LENGTH / 2.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");

    // The fill's section: x in 0..w under the ball's lower arc, centre (r, c), c^2 = r^2 - (r - w)^2.
    let c = (r * r - (r - w) * (r - w)).sqrt();
    let area = w * c - (4.5 * PI / 3.0 - 0.75 * c);
    let expected = 1575.0 + LENGTH * area;
    assert!(
        (b.volume(1e-10).unwrap() - expected).abs() < 1e-9,
        "volume {}, expected {expected}",
        b.volume(1e-10).unwrap()
    );
}

/// The tangent chain of edges through `p`.
fn chain_at(b: &Body, p: [f64; 3]) -> Vec<usize> {
    let e = edge_at(b, p);
    solidcore_ops::tangent_chain(b, None, &[e], &[], 2.0 * PI / 180.0)
        .unwrap()
        .members
}

/// The section a round `r` fills at a wall's foot on a ledge `w` narrower than `r`, over the
/// distances 0 to `w` from the wall, under the ball that touches the wall and the ledge's sharp
/// rim: its area, and its moment about the wall.
fn rim_section(w: f64, r: f64) -> (f64, f64) {
    // the ball's centre stands z over the ledge; the fill's height at x is z - sqrt(r^2 - (x - r)^2)
    let z = (r * r - (r - w) * (r - w)).sqrt();
    let under = 0.5 * ((w - r) * z + r * r * ((w - r) / r).asin()) + 0.25 * PI * r * r;
    let area = w * z - under;
    let moment = 0.5 * w * w * z - r * under + z.powi(3) / 3.0;
    (area, moment)
}

/// A wall's foot whose round is wider than the ledge beside it, along straight walls and round
/// the corner between them (#41649: a tower 30 square, its corner rounded 2, on a plate 4 wider,
/// its corner rounded 6). The ball hangs past the straight ledge by 6.4 degrees at r 4.5, under
/// the tangency tolerance, and rolls on the plate's rim all the same, with the tower in each of
/// the plate's four corners.
#[test]
fn a_foot_round_wider_than_its_ledge_rolls_on_the_rim_round_a_corner() {
    fixes();
    let (tower, ledge, corner) = (30.0, 4.0, 2.0);
    let wide = tower + ledge;
    let options = BlendOptions {
        turn: solidcore_ops::Turn::Mitre,
        ..Default::default()
    };
    for (low_x, low_y) in [(false, false), (true, false), (true, true), (false, true)] {
        // the ledge on the low side of an axis, or on the high one: where the tower starts, and
        // the tower's and the plate's own corners there
        let side = |low: bool| {
            if low {
                (ledge, ledge, 0.0)
            } else {
                (0.0, tower, wide)
            }
        };
        let ((x, tower_x, plate_x), (y, tower_y, plate_y)) = (side(low_x), side(low_y));
        let plate = make_box([0.0, 0.0, -10.0], [wide, wide, 10.0]).unwrap();
        let block = make_box([x, y, 0.0], [tower, tower, 20.0]).unwrap();
        let part = boolean(plate, block, BooleanOp::Union).unwrap().unwrap();
        for (at, r) in [
            ([tower_x, tower_y, 10.0], corner),
            ([plate_x, plate_y, -5.0], corner + ledge),
        ] {
            let e = edge_at(&part, at);
            blend(&part, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        }
        let before = part.volume(1e-10).unwrap();
        for r in [4.1, 4.5, 6.0] {
            let case = format!("the ledge towards ({plate_x}, {plate_y}), r {r}");
            let b = part.copy().unwrap();
            let edges = chain_at(&b, [tower_x, 17.0, 0.0]);
            assert_eq!(edges.len(), 3, "two straight edges and the corner's arc");
            session::certifying(false, || {
                blend_with(
                    &b,
                    Blend::Round,
                    &edges,
                    &[r],
                    &[],
                    Corners::Filled,
                    options,
                )
            })
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            // the section along both walls, and turned a quarter about the corner's axis (Pappus)
            let (area, moment) = rim_section(ledge, r);
            let want = before + 2.0 * (tower - corner) * area + 0.5 * PI * (corner * area + moment);
            let volume = b.volume(1e-10).unwrap();
            assert!(
                (volume - want).abs() < 1e-4,
                "{case}: volume {volume}, expected {want}"
            );
        }
    }
}

/// A foot's round a little larger than its post or wall is high, wider than the ledge it stands on:
/// beside the whole floor the ball hangs past the top edge by a few degrees, but resting on the
/// ledge's rim it touches the wall below the top, and rolls on the rim alone. By hand: the section
/// between the wall, the ledge and the ball, turned about the post's axis (Pappus) or along the wall.
#[test]
fn a_foot_round_larger_than_its_post_is_high_rests_on_a_narrow_ledge_s_rim() {
    fixes();
    for (q, ledge, height, r) in [
        (7.0, 2.5, 4.0, 4.0),
        (7.0, 2.5, 4.0, 4.1),
        (7.0, 2.5, 4.0, 4.3),
        (6.0, 2.0, 5.0, 5.5),
        (70.0, 25.0, 40.0, 41.0),
    ] {
        let (area, moment) = rim_section(ledge, r);
        let reach = (r * r - (r - ledge) * (r - ledge)).sqrt();
        assert!(reach < height, "the ball touches the wall below its top");
        let base = make_cylinder([0.0, 0.0, -9.0], q + ledge, 9.0).unwrap();
        let post = make_cylinder([0.0; 3], q, height).unwrap();
        let post = boolean(base, post, BooleanOp::Union).unwrap().unwrap();
        let block = make_box([0.0, -20.0, -9.0], [30.0, 20.0 + ledge, 9.0]).unwrap();
        let wall = make_box([0.0, -20.0, 0.0], [30.0, 20.0, height]).unwrap();
        let wall = boolean(block, wall, BooleanOp::Union).unwrap().unwrap();
        for (b, at, added) in [
            (post, [q, 0.0, 0.0], 2.0 * PI * (q * area + moment)),
            (wall, [15.0, 0.0, 0.0], 30.0 * area),
        ] {
            let case = format!("post {q}, ledge {ledge}, height {height}, r {r}, edge at {at:?}");
            let want = b.volume(1e-10).unwrap() + added;
            let e = edge_at(&b, at);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let volume = b.volume(1e-10).unwrap();
            assert!(
                (volume - want).abs() < 1e-8 * want,
                "{case}: volume {volume}, expected {want}"
            );
        }
    }
}

/// #42616: the same with a rounded top edge the ball touches above the post's straight wall: it rolls
/// on the ledge's rim and on that round. By hand, in the plane through the axis: the ball's centre
/// lies `r` from the rim and `r + top` from the centre of the top's round; the section between post
/// and ball is turned about the axis, slice by slice. The post is turned, so its seam lies elsewhere.
#[test]
fn a_foot_round_on_a_narrow_ledge_s_rim_ends_on_the_round_of_the_post_s_top() {
    fixes();
    for (q, ledge, height, top, r, turn) in [
        (5.292_f64, 1.333_f64, 3.917_f64, 0.716_f64, 5.244_f64, 0.0),
        (5.292, 1.333, 3.917, 0.716, 4.9, 2.15),
        (5.292, 1.333, 3.917, 0.716, 5.3, 4.71),
        (9.7788, 2.5987, 6.0742, 2.5654, 6.0898, 0.65),
        (44.7963, 19.0171, 42.9857, 12.3364, 53.5155, 4.71),
    ] {
        let case = format!("post {q}, ledge {ledge}, height {height}, top {top}, r {r}");
        let (rim, round) = ([q + ledge, 0.0], [q - top, height - top]);
        let (dx, dz) = (round[0] - rim[0], round[1] - rim[1]);
        let apart = (dx * dx + dz * dz).sqrt();
        let along = (r * r - (r + top) * (r + top) + apart * apart) / (2.0 * apart);
        let off = (r * r - along * along).sqrt();
        let ball = [
            rim[0] + (along * dx + off * dz) / apart,
            rim[1] + (along * dz - off * dx) / apart,
        ];
        let reach = round[1] + (ball[1] - round[1]) * top / (r + top);
        assert!(reach > height - top && reach < height, "{case}: {reach}");
        let slice = |z: f64| {
            let outer = ball[0] - (r * r - det::powi(z - ball[1], 2)).sqrt();
            let up = (z - round[1]).max(0.0);
            let inner = round[0] + (top * top - up * up).sqrt();
            PI * (outer * outer - inner * inner)
        };
        let mut added = 0.0;
        for (from, to) in [(0.0, round[1]), (round[1], reach)] {
            let n = 2_000;
            let step = (to - from) / f64::from(n);
            for i in 0..n {
                let z = from + step * f64::from(i);
                added += step / 6.0 * (slice(z) + 4.0 * slice(z + 0.5 * step) + slice(z + step));
            }
        }
        let base = make_cylinder([0.0, 0.0, -9.0], q + ledge, 9.0).unwrap();
        let post = make_cylinder([0.0; 3], q, height).unwrap();
        let b = boolean(base, post, BooleanOp::Union).unwrap().unwrap();
        let rounded = |b: &Body, at: [f64; 3], r: f64| {
            let e = edge_at(b, at);
            blend(b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        };
        rounded(&b, [0.0, q, height], top);
        b.transform(&solidcore_ops::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
            .unwrap();
        let want = b.volume(1e-10).unwrap() + added;
        // (clear of the seam)
        let at = turn + 1.0;
        rounded(&b, [q * det::cos(at), q * det::sin(at), 0.0], r);
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let volume = b.volume(1e-10).unwrap();
        assert!(
            (volume - want).abs() < 1e-8 * want,
            "{case}: volume {volume}, expected {want}"
        );
    }
}

/// #43150: a post's foot round on a disc whose top rim is rounded, wider than the flat the rim's
/// round leaves. Beside the flat continued the ball would touch the post a hair above its top (0.6
/// degrees past the post's top edge at r 4.55 on the post 4.5 high, 3.2 at r 5.3 on the one 5
/// high), and it was rolled onto that edge, then refused. The flat's side rolls onto the rim's
/// round, and there the ball touches the post below its top.
///
/// By hand, in the plane through the axis, x from the post's wall and z from the flat: the flat is
/// `a` wide, then rounds over `r1` about (a, -r1). The ball's centre (r, c) is `r + r1` from that
/// centre: `c = sqrt((r + r1)^2 - (r - a)^2) - r1`, under the post's height. The fill between the
/// wall, the flat, the rim's round and the ball has its area and its moment about the wall by
/// Green's theorem (the integrals of x dz and x^2 dz / 2 round it; the wall and the flat add
/// nothing), and is turned about the axis, the post's radius from the wall (Pappus).
#[test]
fn a_post_s_foot_round_a_hair_past_its_top_rolls_onto_the_ledge_s_rounded_rim() {
    fixes();
    let (disc, post, a, r1) = (13.0_f64, 7.0_f64, 3.0_f64, 3.0_f64);
    // the integrals of x dz and of x^2 dz along the arc (cx + rad cos t, cz + rad sin t), up to t
    let x_dz = |cx: f64, rad: f64, t: f64| {
        rad * (cx * det::sin(t) + rad * (t / 2.0 + det::sin(2.0 * t) / 4.0))
    };
    let x2_dz = |cx: f64, rad: f64, t: f64| {
        let s = det::sin(t);
        rad * (cx * cx * s
            + 2.0 * cx * rad * (t / 2.0 + det::sin(2.0 * t) / 4.0)
            + rad * rad * (s - s * s * s / 3.0))
    };
    // away from the seam
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    for (height, r) in [
        (4.5_f64, 4.55_f64),
        (4.5, 4.6),
        (4.5, 4.68),
        (4.0, 4.05),
        (4.0, 4.08),
        (5.0, 5.3),
    ] {
        let case = format!("post {height} high, r {r}");
        let c = ((r + r1) * (r + r1) - (r - a) * (r - a)).sqrt() - r1;
        assert!(
            r > a && c < height,
            "{case}: on the rim's round, below the top"
        );
        // the contact on the rim's round, at t1 about its centre; on the ball, half a turn on.
        // Counter-clockwise: the flat's end down the rim's round, the ball up to the wall
        let t1 = det::atan2(c + r1, r - a);
        let s0 = t1 - PI;
        let area = x_dz(a, r1, t1) - x_dz(a, r1, PI / 2.0) + x_dz(r, r, -PI) - x_dz(r, r, s0);
        let moment =
            0.5 * (x2_dz(a, r1, t1) - x2_dz(a, r1, PI / 2.0) + x2_dz(r, r, -PI) - x2_dz(r, r, s0));
        let b = boolean(
            make_cylinder([0.0; 3], disc, 5.0).unwrap(),
            make_cylinder([0.0, 0.0, 4.0], post, height + 1.0).unwrap(),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let rim = edge_at(&b, [disc * diagonal, disc * diagonal, 5.0]);
        blend(&b, Blend::Round, &[rim], &[r1], &[], Corners::Filled).unwrap();
        let want = b.volume(1e-10).unwrap() + 2.0 * PI * (post * area + moment);
        let foot = edge_at(&b, [post * diagonal, post * diagonal, 5.0]);
        blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let volume = b.volume(1e-10).unwrap();
        assert!(
            (volume - want).abs() < 1e-8 * want,
            "{case}: volume {volume}, expected {want}"
        );
    }
}

/// #43150: a plain post's foot round larger than fits on its disc's narrow ledge (a disc 12 in
/// radius, the post 8.5 and standing 4 over it). Rolled onto the disc's sharp rim, `w` = 3.5 from
/// the wall, the ball's centre stands `sqrt(r^2 - (r - w)^2)` over the ledge: the post's height at
/// `r = (w^2 + 16) / (2 w)` = 4.0357, the largest that fits. Past it the round is refused naming a
/// size up to that one. Beside the flat continued the ball also hangs past the post's top edge,
/// and was rolled onto it: the refusal then named 3.499, where the ball reaches the rim, and a
/// reduced round came out 13% smaller than fits. The named size builds, its fill by hand
/// ([`rim_section`]) turned about the axis.
#[test]
fn a_post_s_foot_round_too_large_for_its_ledge_names_the_size_the_post_s_top_allows() {
    fixes();
    let (disc, post, rise) = (12.0_f64, 8.5_f64, 4.0_f64);
    let w = disc - post;
    let largest = (w * w + rise * rise) / (2.0 * w);
    // away from the seam
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    for r in [4.1, 4.3, 4.8] {
        let b = boolean(
            make_cylinder([0.0; 3], disc, 9.0).unwrap(),
            make_cylinder([0.0, 0.0, 8.0], post, 1.0 + rise).unwrap(),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let before = b.volume(1e-10).unwrap();
        let foot = edge_at(&b, [post * diagonal, post * diagonal, 9.0]);
        let size = match blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled) {
            Err(Error::TooLarge { size, .. }) => size,
            other => panic!("r {r}: {other:?}"),
        };
        assert!(
            size <= largest && size > largest - 0.01,
            "r {r}: named {size}, the largest that fits {largest}"
        );
        let (area, moment) = rim_section(w, size);
        let want = before + 2.0 * PI * (post * area + moment);
        blend(&b, Blend::Round, &[foot], &[size], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}, named {size}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}, named {size}: {report}");
        let volume = b.volume(1e-10).unwrap();
        assert!(
            (volume - want).abs() < 1e-8 * want,
            "r {r}, named {size}: volume {volume}, expected {want}"
        );
    }
}

/// What a foot's round `r` adds to a post of radius `q` that stands on a ledge `flat` wide, rounded
/// `rim` beyond it, where the ball rolls onto that round: the ball's centre stands `c` over the ledge
/// and `r + rim` from the centre of the rim's round. The section under the ball, turned about the
/// post's axis slice by slice over the ball's angle; and `c`, the height at which the ball touches the
/// post.
fn foot_onto_a_rounded_rim(q: f64, flat: f64, rim: f64, r: f64) -> (f64, f64) {
    let c = ((r + rim) * (r + rim) - (r - flat) * (r - flat)).sqrt() - rim;
    let end = flat + (r - flat) * rim / (r + rim);
    let slice = |t: f64| {
        let x = r * (1.0 - det::cos(t));
        let floor = if x <= flat {
            0.0
        } else {
            (rim * rim - (x - flat) * (x - flat)).max(0.0).sqrt() - rim
        };
        2.0 * PI * (q + x) * (c - r * det::sin(t) - floor) * r * det::sin(t)
    };
    let mut added = 0.0;
    for (from, to) in [(0.0, flat), (flat, end)] {
        let (from, to) = (det::acos(1.0 - from / r), det::acos(1.0 - to / r));
        let n = 2_000;
        let step = (to - from) / f64::from(n);
        for i in 0..n {
            let t = from + step * f64::from(i);
            added += step / 6.0 * (slice(t) + 4.0 * slice(t + 0.5 * step) + slice(t + step));
        }
    }
    (added, c)
}

/// A post of radius 7, `height` high, on a disc of radius 13 whose rim is rounded `rim`.
fn post_on_a_rounded_disc(height: f64, rim: f64) -> Body {
    let base = make_cylinder([0.0, 0.0, -5.0], 13.0, 5.0).unwrap();
    let post = make_cylinder([0.0; 3], 7.0, height).unwrap();
    let b = boolean(base, post, BooleanOp::Union).unwrap().unwrap();
    // (clear of the seam)
    let e = edge_at(&b, [13.0 * det::cos(1.0), 13.0 * det::sin(1.0), 0.0]);
    blend(&b, Blend::Round, &[e], &[rim], &[], Corners::Filled).unwrap();
    b
}

/// #43150: more posts on ledges whose rims are rounded, beside those of
/// [`a_post_s_foot_round_a_hair_past_its_top_rolls_onto_the_ledge_s_rounded_rim`]: closer to the radius
/// from which the ball beside the whole floor hangs past the post's top edge by more than the angle
/// tolerance, `height` / (1 - sin 0.5), below it and above; a wider ledge with a smaller round; and
/// posts that lie on their side. The ball rolls on the rim's round alone in all of them.
#[test]
fn a_foot_round_larger_than_its_post_is_high_rolls_onto_the_round_of_the_ledge_s_rim() {
    fixes();
    for (height, rim, radii) in [
        (4.5, 3.0, &[4.51, 4.538, 4.541][..]), // limit 4.5396, largest 4.6875
        (4.0, 3.0, &[4.03][..]),               // 4.0352, 4.0833
        (5.0, 3.0, &[5.04, 5.05][..]),         // 5.0440, 5.3333
        (5.5, 2.0, &[5.53, 5.6, 5.68][..]),    // 5.5484, 5.6875
    ] {
        for (i, &r) in radii.iter().enumerate() {
            let case = format!("height {height}, rim {rim}, r {r}");
            let (added, touches) = foot_onto_a_rounded_rim(7.0, 6.0 - rim, rim, r);
            assert!(
                touches < height,
                "{case}: the ball touches the post at {touches}"
            );
            let b = post_on_a_rounded_disc(height, rim);
            let want = b.volume(1e-10).unwrap() + added;
            // upright, and lying on its side
            let angle = if i % 2 == 0 { 0.0 } else { 0.5 * PI };
            let turn = solidcore_ops::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], angle);
            b.transform(&turn.unwrap()).unwrap();
            // (clear of the seam)
            let (x, y) = (7.0 * det::cos(1.0), 7.0 * det::sin(1.0));
            let at = [x, y * det::cos(angle), y * det::sin(angle)];
            let e = edge_at(&b, at);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let volume = b.volume(1e-10).unwrap();
            assert!(
                (volume - want).abs() < 1e-8 * want,
                "{case}: volume {volume}, expected {want}"
            );
        }
    }
}

/// The same past the largest radius: the ball on the rim's round would touch the post above its top.
/// The refusal names a size that rolls onto the rim's round, not one that stays on the flat ledge.
#[test]
fn a_foot_round_too_large_for_its_post_beside_a_rounded_rim_names_the_largest_that_rolls_on_it() {
    fixes();
    let b = post_on_a_rounded_disc(4.5, 3.0);
    let e = edge_at(&b, [7.0 * det::cos(1.0), 7.0 * det::sin(1.0), 0.0]);
    match blend(&b, Blend::Round, &[e], &[4.7], &[], Corners::Filled) {
        Err(Error::TooLarge { size, .. }) => {
            assert!(
                size > 4.68 && size <= 4.6875,
                "largest by hand 4.6875: {size}"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// A straight wall's foot beside a rounded rim, on either side of the same limit: it built before and
/// must go on building. By hand: the section of [`added_area`], along the wall.
#[test]
fn a_wall_s_foot_round_larger_than_the_wall_is_high_rolls_onto_the_round_of_the_ledge_s_rim() {
    fixes();
    for r in [4.51, 4.55, 4.65] {
        let block = make_box([0.0, -10.0, -8.0], [30.0, 16.0, 8.0]).unwrap();
        let wall = make_box([0.0, -10.0, 0.0], [30.0, 10.0, 4.5]).unwrap();
        let b = boolean(block, wall, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&b, [15.0, 6.0, 0.0]);
        blend(&b, Blend::Round, &[e], &[3.0], &[], Corners::Filled).unwrap();
        let want = b.volume(1e-10).unwrap() + 30.0 * added_area(3.0, 3.0, r);
        let e = edge_at(&b, [15.0, 0.0, 0.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let volume = b.volume(1e-10).unwrap();
        assert!(
            (volume - want).abs() < 1e-8 * want,
            "r {r}: {volume}, expected {want}"
        );
    }
}

/// A bar with a round top, swept along z, and beside it a plate 12 high whose end slopes `slope`
/// degrees: in the section x-y the bar's side x = `side` runs up into a round of radius `side`,
/// then tangent into the top's round of radius `big` about (-`across`, 1 - `big`). The plate's top is
/// y = 0, and the slope runs down from z = 5 there.
fn bar_and_sloped_plate(big: f64, side: f64, across: f64, slope: f64) -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::{create_arc, create_line_segment};
    use solidcore::sweep::api_brep::create_linear_sweep;
    // the two rounds' centres, and the direction from one to the other, where they meet
    let low = 1.0 - big;
    let rise = ((big - side) * (big - side) - across * across).sqrt();
    let (centre, meet) = (low + rise, det::atan2(rise, across).to_degrees());
    let bar = common::built(|k| {
        let p = |x: f64, y: f64| Point3::new(x, y, -20.0);
        let curves = [
            KCurve::from(create_line_segment(p(-across, -20.0), p(side, -20.0))?),
            KCurve::from(create_line_segment(p(side, -20.0), p(side, centre))?),
            KCurve::from(create_arc(p(0.0, centre), side, 0.0, meet)?),
            KCurve::from(create_arc(p(-across, low), big, meet, 90.0)?),
            KCurve::from(create_line_segment(p(-across, 1.0), p(-across, -20.0))?),
        ];
        let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
        create_linear_sweep(k, &refs, solidcore::Vec3::new(0.0, 0.0, 1.0), 30.0, true)
    });
    let plate = common::built(|k| {
        let foot = 5.0 - 12.0 / det::tan(slope.to_radians());
        let corners = [(0.0, 5.0), (0.0, 10.0), (-12.0, 10.0), (-12.0, foot)];
        let mut sides = Vec::new();
        for (i, &(y, z)) in corners.iter().enumerate() {
            let (to_y, to_z) = corners[(i + 1) % 4];
            let line = create_line_segment(Point3::new(0.0, y, z), Point3::new(0.0, to_y, to_z))?;
            sides.push(KCurve::from(line));
        }
        let refs: Vec<Option<&KCurve>> = sides.iter().map(Some).collect();
        create_linear_sweep(k, &refs, solidcore::Vec3::new(1.0, 0.0, 0.0), 20.0, true)
    });
    boolean(bar, plate, BooleanOp::Union).unwrap().unwrap()
}

/// #43614: the foot of a plate's slope on a round-topped bar, rounded along its whole tangent
/// chain. The slope thins out where the plate's top meets the bar's top round, so along the chain's
/// last edge the ball's contact lies past the slope's upper edge, which ends at that edge's own end.
/// It hangs over that edge only 0.6 to 4.6 degrees short of the plate's top, and there it was
/// rolled onto it, the round before it on the chain not: no closed solid. It stays on the slope
/// carried on, cut off at the plate's top, as at smaller radii.
///
/// The volume added, by hand: with y the height, the slope is `z = 5 + y cot s`. The ball's centre
/// runs `r` outside the bar's section, at (cx, cy), at `cz = 5 + cy cot s - r / sin s`. At (x, y) the
/// round's surface lies at the largest `cz + sqrt(r^2 - (x - cx)^2 - (y - cy)^2)` over the centres,
/// and the fill is what is left up to the slope, over y from -12 to 0 and x from the bar to the
/// contact on the slope, `cx` where `cy = y + r cos s`. Integrated numerically, apart from the
/// kernel (Gauss, 12 and 20 points a piece, which agree within 2e-8).
#[test]
fn a_foot_round_on_a_slope_that_thins_out_stays_on_the_slope() {
    fixes();
    for (big, side, across, slope, r, want) in [
        (15.0, 2.5, 5.0, 45.0, 1.0, 3.21472288),
        (15.0, 2.5, 5.0, 45.0, 1.2, 4.61938428),
        (12.0, 3.0, 4.0, 40.0, 1.2, 4.92907941),
        (12.0, 3.0, 4.0, 50.0, 0.8, 1.89984067),
        (15.0, 3.0, 5.0, 60.0, 0.8, 1.73478260),
    ] {
        let case = format!("rounds {big} and {side}, slope {slope}, r {r}");
        let b = bar_and_sloped_plate(big, side, across, slope);
        let before = b.volume(1e-10).unwrap();
        let foot = [side, -8.0, 5.0 - 8.0 / det::tan(slope.to_radians())];
        let edges = chain_at(&b, foot);
        assert_eq!(edges.len(), 3, "{case}: the bar's side and both its rounds");
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let added = b.volume(1e-10).unwrap() - before;
        assert!(
            (added - want).abs() < 1e-6,
            "{case}: adds {added}, not {want}"
        );
    }
}

/// An outline in the xy plane swept `height` up.
fn upright(outline: &[[f64; 2]; 4], height: f64) -> Body {
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;
    common::built(|k| {
        let mut sides = Vec::new();
        for (i, p) in outline.iter().enumerate() {
            let q = outline[(i + 1) % 4];
            let from = Point3::new(p[0], p[1], 0.0);
            let to = Point3::new(q[0], q[1], 0.0);
            sides.push(KCurve::from(create_line_segment(from, to)?));
        }
        let sides: Vec<_> = sides.iter().map(Some).collect();
        let up = solidcore::Vec3::new(0.0, 0.0, 1.0);
        create_linear_sweep(k, &sides, up, height, true)
    })
}

/// A boss on a block's side, closer to a slot than the round at its foot is wide: the ball rests
/// on the slot's rim (#41966). The rim runs down where the foot runs up, and the block's side has
/// its second parameter up, as a sketch's extrusion has: the round's points, sorted on the side's
/// own edge by their feet on the rim's pipe, came in the wrong order, and the round was refused
/// with the slot on the boss's left. By hand: the four points boss centre, foot, rim and ball
/// centre bound the added section, a sector of the boss and one of the ball.
#[test]
fn a_boss_foot_round_wider_than_the_strip_to_a_slot_rests_on_its_rim_on_either_side() {
    fixes();
    let height = 10.0;
    let block = [[-30.0, -20.0], [30.0, -20.0], [30.0, 0.0], [-30.0, 0.0]];
    for (rb, strip, r) in [
        (3.0_f64, 1.0_f64, 2.0_f64),
        (4.0, 0.3, 1.0),
        (3.0, 1.5, 3.0),
    ] {
        let up = 0.1; // the boss's axis above the block's side
        let foot = (rb * rb - up * up).sqrt();
        let rim = foot + strip;
        // the ball's centre, `r` from the rim and `rb + r` from the axis
        let apart = det::hypot(rim, up);
        let along = (det::powi(rb + r, 2) - r * r + apart * apart) / (2.0 * apart);
        let across = (det::powi(rb + r, 2) - along * along).sqrt();
        let ball = [
            (along * rim + across * up) / apart,
            up + (across * rim - along * up) / apart,
        ];
        let corners = [[0.0, up], [foot, 0.0], [rim, 0.0], ball];
        let twice: f64 = (0..4)
            .map(|i| {
                let (p, q) = (corners[i], corners[(i + 1) % 4]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        let turn = |at: [f64; 2], a: [f64; 2], b: [f64; 2]| {
            let ([ax, ay], [bx, by]) = ([a[0] - at[0], a[1] - at[1]], [b[0] - at[0], b[1] - at[1]]);
            det::atan2(ax * by - ay * bx, ax * bx + ay * by).abs()
        };
        let sectors = rb * rb * turn([0.0, up], [foot, 0.0], ball)
            + r * r * turn(ball, [0.0, up], [rim, 0.0]);
        let want = height * 0.5 * (twice - sectors);
        for side in [-1.0, 1.0] {
            for over in [0.0, 1.0] {
                let what = format!("boss {rb}, strip {strip}, r {r}, side {side}, over {over}");
                let near = if side < 0.0 { -rim - 4.0 } else { rim };
                let slot = make_box([near, -5.0, 0.0], [4.0, 5.0 + over, height]).unwrap();
                let cut = boolean(upright(&block, height), slot, BooleanOp::Subtract);
                let boss = seamed_cylinder(([0.0, up], rb), 90.0, 0.0, height);
                let b = boolean(cut.unwrap().unwrap(), boss, BooleanOp::Union)
                    .unwrap()
                    .unwrap();
                let v0 = b.volume(1e-9).unwrap();
                let e = edge_at(&b, [side * foot, 0.0, height / 2.0]);
                blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                    .unwrap_or_else(|err| panic!("{what}: {err:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{what}: {report}");
                let added = b.volume(1e-9).unwrap() - v0;
                assert!(
                    (added - want).abs() < 1e-6,
                    "{what}: adds {added}, not {want}"
                );
            }
        }
    }
}

/// tangency-labs/solidcraft#44060: a round boss on a block's side beside a slot, with a round at
/// its foot wider than the strip between them. The block goes on above both the boss and the
/// slot. The ball should rest on the slot's edge, so a 2 mm round on the issue's 1 mm strip (the
/// slot at x = 4) adds 3.3222 mm³. The probe past the blended edge's end used to read the boss's
/// surface past its top, find the side face above the slot and stop the round from resting on the
/// rim; the application then carried the side face on and added 4.1950 mm³. The seam is checked
/// at a quarter, half and three quarters of a turn from the foot; a seam on the foot, or the
/// 1 mm round with the seam 5 degrees away, takes the smooth-seam rollover path of
/// tangency-labs/solidcraft#41579.
#[test]
fn a_boss_foot_round_beside_a_slot_in_a_taller_block_rests_on_the_slot_s_rim() {
    fixes();
    let check = |up: f64,
                 rb: f64,
                 rim: f64,
                 r: f64,
                 block_height: f64,
                 boss_height: f64,
                 seam_deg: f64,
                 what: &str| {
        let foot = (rb * rb - up * up).sqrt();
        // By hand, as in the test above: the boss centre, foot, rim and ball centre bound the
        // added section, less a sector of the boss and one of the ball.
        let apart = det::hypot(rim, up);
        let along = (det::powi(rb + r, 2) - r * r + apart * apart) / (2.0 * apart);
        let across = (det::powi(rb + r, 2) - along * along).sqrt();
        let ball = [
            (along * rim + across * up) / apart,
            up + (across * rim - along * up) / apart,
        ];
        let corners = [[0.0, up], [foot, 0.0], [rim, 0.0], ball];
        let twice: f64 = (0..4)
            .map(|i| {
                let (p, q) = (corners[i], corners[(i + 1) % 4]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        let turn = |at: [f64; 2], a: [f64; 2], b: [f64; 2]| {
            let ([ax, ay], [bx, by]) = ([a[0] - at[0], a[1] - at[1]], [b[0] - at[0], b[1] - at[1]]);
            det::atan2(ax * by - ay * bx, ax * bx + ay * by).abs()
        };
        let sectors = rb * rb * turn([0.0, up], [foot, 0.0], ball)
            + r * r * turn(ball, [0.0, up], [rim, 0.0]);
        let want = boss_height * 0.5 * (twice - sectors);

        let block = make_box([-20.0, -20.0, 0.0], [40.0, 20.0, block_height]).unwrap();
        let slot = make_box([rim, -5.0, 0.0], [4.0, 5.0, boss_height + 1.0]).unwrap();
        let cut = boolean(block, slot, BooleanOp::Subtract).unwrap().unwrap();
        let boss = seamed_cylinder(([0.0, up], rb), seam_deg, 0.0, boss_height);
        let b = boolean(cut, boss, BooleanOp::Union).unwrap().unwrap();
        let v0 = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [foot, 0.0, boss_height / 2.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{what}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {report}");
        let added = b.volume(1e-9).unwrap() - v0;
        assert!(
            (added - want).abs() < 1e-6,
            "{what}: adds {added}, not {want}"
        );
        added
    };

    let rb = 3.0;
    // The 2 mm round on the 1 mm strip, with the seam on the foot and a quarter, half and three
    // quarters of a turn from it.
    for seam_deg in [90.0, 180.0, 270.0] {
        let added = check(
            0.1,
            rb,
            4.0,
            2.0,
            20.0,
            10.0,
            seam_deg,
            &format!("2 mm round, seam {seam_deg} degrees"),
        );
        assert!(
            (added - 3.322155975173686).abs() < 1e-6,
            "2 mm round, seam {seam_deg} degrees: adds {added}"
        );
    }
}

/// The foot of a pocket's wall that is straight between two arcs, the pocket cut open by the
/// block's front: a round exactly as wide as the floor before the straight part ends on the
/// front's edge there and runs past the front along both arcs (#41681: 2.2).
#[test]
fn a_foot_round_as_wide_as_its_floor_is_cut_off_by_the_front_along_the_wall_s_arcs() {
    fixes();
    let (front, wall, half) = (1.8, 4.0, 5.0);
    let mut part = make_box([-15.0, front, 0.0], [30.0, 10.2, 10.0]).unwrap();
    let mut pocket = make_box([-half, -wall, 5.0], [2.0 * half, 2.0 * wall, 9.0]).unwrap();
    for x in [-half, half] {
        let end = make_cylinder([x, 0.0, 5.0], wall, 9.0).unwrap();
        pocket = boolean(pocket, end, BooleanOp::Union).unwrap().unwrap();
    }
    part = boolean(part, pocket, BooleanOp::Subtract).unwrap().unwrap();
    let before = part.volume(1e-10).unwrap();
    let floor = wall - front;
    for r in [2.1, floor] {
        let b = part.copy().unwrap();
        let edges = chain_at(&b, [0.0, wall, 5.0]);
        session::certifying(false, || {
            blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
        })
        .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        // the quarter-square fill along the line, and at both arcs together the fill's height at
        // the distance q from the arc's axis over the part of that circle behind the front, by
        // Simpson's rule in t with q = low + r (1 - cos t) / 2, smooth at both ends
        let low = wall - r;
        let at = |t: f64| {
            let q = low + 0.5 * r * (1.0 - t.cos());
            let height = r - (r * r - (q - low) * (q - low)).max(0.0).sqrt();
            height * q * (front / q).min(1.0).acos() * 0.5 * r * t.sin()
        };
        let steps = 4000_u32;
        let h = PI / f64::from(steps);
        let sum: f64 = (0..=steps)
            .map(|i| {
                let weight = match i {
                    0 => 1.0,
                    i if i == steps => 1.0,
                    i if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                weight * at(h * f64::from(i))
            })
            .sum();
        let arcs = 2.0 * sum * h / 3.0;
        let want = before + (1.0 - PI / 4.0) * r * r * 2.0 * half + arcs;
        let volume = b.volume(1e-10).unwrap();
        assert!(
            (volume - want).abs() < 1e-4,
            "r {r}: volume {volume}, expected {want}"
        );
    }
}

/// The arch over the wall of [`arched_l`] (#16948: a sharp edge that is neither a line nor a
/// circle), in the plane x = 0 or 2: `(Y, Z, Y', Z')` at `s` in [0, 1], the quartic Bezier
/// through `(20, z0)`, `(15, z0)`, `(10, z0 + 8 bump / 3)`, `(5, z0)`, `(0, z0)`, whose height is
/// `z0 + 16 bump s^2 (1 - s)^2`: `z0` at both ends, level there, `z0 + bump` at the middle.
fn arch(z0: f64, bump: f64, s: f64) -> (f64, f64, f64, f64) {
    let w = s * (1.0 - s);
    (
        20.0 * (1.0 - s),
        z0 + 16.0 * bump * w * w,
        -20.0,
        32.0 * bump * w * (1.0 - 2.0 * s),
    )
}

/// The L of a floor 20 x 20 x 2 and a wall 2 thick (x in 0..2) along y, whose top is [`arch`]:
/// the wall's profile in x = 0 extruded 2 along x, joined to the floor.
fn arched_l(z0: f64, bump: f64) -> Body {
    arched_l_run(z0, bump, false)
}

/// [`arched_l`], its wall's profile run the other way round where `reversed`: the same solid,
/// its arch drawn from y = 0 to 20 instead of from 20 to 0.
fn arched_l_run(z0: f64, bump: f64, reversed: bool) -> Body {
    use solidcore_ops::sweep::{extrude, Curve as Path, DraftCorner};
    let mut points: Vec<[f64; 4]> = [
        [20.0, z0],
        [15.0, z0],
        [10.0, z0 + 8.0 * bump / 3.0],
        [5.0, z0],
        [0.0, z0],
    ]
    .iter()
    .map(|&[y, z]| [0.0, y, z, 1.0])
    .collect();
    let mut corners = [
        [0.0, 0.0, z0],
        [0.0, 0.0, 0.0],
        [0.0, 20.0, 0.0],
        [0.0, 20.0, z0],
    ];
    if reversed {
        points.reverse();
        corners.reverse();
    }
    let mut profile: Vec<Path> = corners
        .windows(2)
        .filter_map(|ends| match ends {
            &[start, end] => Some(Path::Line { start, end }),
            _ => None,
        })
        .collect();
    profile.push(Path::Nurbs {
        degree: 4,
        points,
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
    });
    let wall = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        2.0,
        0.0,
        DraftCorner::Tangent,
        true,
    )
    .unwrap();
    let floor = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 2.0]).unwrap();
    boolean(floor, wall, BooleanOp::Union).unwrap().unwrap()
}

/// The centre of the ball of radius `r` on the floor z = 2 of [`arched_l`] that touches the
/// wall's top edge `q = (2, Y(s), Z(s))` (its centre `r` above the floor, `r` from q, and square
/// to the edge's tangent at q, `(c - q) . q' = 0`), on the side away from the wall.
fn arch_ball(z0: f64, bump: f64, r: f64, s: f64) -> [f64; 3] {
    let (y, z, dy, dz) = arch(z0, bump, s);
    let zc = 2.0 + r;
    let yc = y - (zc - z) * dz / dy;
    let xc = 2.0 + (r * r - (yc - y) * (yc - y) - (zc - z) * (zc - z)).sqrt();
    [xc, yc, zc]
}

/// The `n` Gauss-Legendre nodes and weights on [-1, 1] (Newton on the Legendre polynomial).
fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    let nf = n as f64;
    (0..n)
        .map(|i| {
            let mut x = (PI * (i as f64 + 0.75) / (nf + 0.5)).cos();
            let mut dp = 0.0;
            for _ in 0..100 {
                let (mut p0, mut p1) = (1.0, x);
                for k in 2..=n {
                    let kf = k as f64;
                    let p2 = ((2.0 * kf - 1.0) * x * p1 - (kf - 1.0) * p0) / kf;
                    p0 = p1;
                    p1 = p2;
                }
                dp = nf * (x * p1 - p0) / (x * x - 1.0);
                let dx = p1 / dp;
                x -= dx;
                if dx.abs() < 1e-16 {
                    break;
                }
            }
            (x, 2.0 / ((1.0 - x * x) * dp * dp))
        })
        .collect()
}

/// What the round of radius `r` rolling on the floor and on the wall's top edge adds to
/// [`arched_l`]: over the floor between the wall and the ball's contact line, the height of the
/// balls' lower envelope above the floor, `min_s zc - sqrt(r^2 - |(x, y) - (xc, yc)(s)|^2)` over
/// the balls of [`arch_ball`], integrated by Gauss-Legendre (48 x 48) between y = 0 and 20 (the
/// end faces), from x = 2 to the contact line x = xc(s) where yc(s) = y. The minimum is found on
/// a scan of the balls refined by golden sections.
fn arch_fill(z0: f64, bump: f64, r: f64) -> f64 {
    let ball = |s: f64| arch_ball(z0, bump, r, s);
    // the ball whose centre is over y (yc falls from 20 to 0 as s runs from 0 to 1)
    let over = |y: f64| {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if ball(mid)[1] > y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let height = |x: f64, y: f64| {
        let low = |s: f64| {
            let c = ball(s);
            let d = r * r - (x - c[0]) * (x - c[0]) - (y - c[1]) * (y - c[1]);
            if d < 0.0 {
                f64::INFINITY
            } else {
                c[2] - d.sqrt()
            }
        };
        let n = 400_u32;
        let step = 1.0 / f64::from(n);
        let best = (0..=n)
            .map(|i| f64::from(i) * step)
            .min_by(|a, b| low(*a).total_cmp(&low(*b)))
            .unwrap();
        let (mut a, mut b) = ((best - step).max(0.0), (best + step).min(1.0));
        let g = 0.5 * (5.0_f64.sqrt() - 1.0);
        for _ in 0..80 {
            let (c, d) = (b - g * (b - a), a + g * (b - a));
            if low(c) < low(d) {
                b = d;
            } else {
                a = c;
            }
        }
        low(0.5 * (a + b)) - 2.0
    };
    let nodes = gauss_legendre(48);
    let mut total = 0.0;
    for &(ty, wy) in &nodes {
        let y = 10.0 + 10.0 * ty;
        let xf = ball(over(y))[0];
        let half = 0.5 * (xf - 2.0);
        let mut row = 0.0;
        for &(tx, wx) in &nodes {
            row += wx * height(2.0 + half * (1.0 + tx), y);
        }
        total += wy * 10.0 * half * row;
    }
    total
}

/// The oracle itself: on a level wall (no arch) it is the closed form of the round rolling on
/// the wall's top edge (`wr696_fit_sizes.rs`), the section 8.5 sqrt 80 - 40.5 asin(sqrt 80 / 9)
/// of a wall 8 above the floor at r 9, times the 20 along y.
#[test]
fn the_arch_fill_oracle_is_the_level_wall_s_closed_form() {
    let section = 8.5 * 80.0_f64.sqrt() - 40.5 * (80.0_f64.sqrt() / 9.0).asin();
    let fill = arch_fill(10.0, 0.0, 9.0);
    assert!(
        (fill - 20.0 * section).abs() < 1e-9 * fill,
        "{fill} vs {}",
        20.0 * section
    );
}

/// #16948 (part): a concave round wider than the wall beside its edge rolls on the wall's sharp
/// top edge, as on a level wall (`a_concave_round_past_a_wall_rolls_on_its_top_edge_and_ends_on_the_end_faces`),
/// where that edge is neither a line nor a circle: the arch of [`arch`], 9 at the ends and 10.125
/// at the middle, under the round's rail on the wall (2 + 9 = 11 above the floor) all along.
/// The ball's support on that side is the pipe swept about the edge; it was refused, no support
/// being made about such a curve. The wall's inner face is consumed and the round takes its place
/// between the floor and the edge, which stays sharp: one face for one, and the faces, edges and
/// vertices as many as before (the edge's two ends at the floor move out to the rail's, the wall
/// face's two upright edges become the round's ends on the end faces), and the arch's edge
/// stays an edge, between the arch and the round. Valid at every level, one
/// solid, the arch and the round its only faces not on a plane, its volume the L's plus
/// [`arch_fill`] within the fit's bound (the solver's 1e-5 over the round's face of about
/// 20 x 12).
#[test]
fn a_round_wider_than_an_arched_wall_rolls_on_its_curved_top_edge() {
    fixes();
    let (z0, bump, r) = (9.0, 1.125, 9.0);
    let b = arched_l(z0, bump);
    let before = b.volume(1e-10).unwrap();
    // the L: 8 faces (the bottom, the floor's top, its sides at x = 20, y = 0 and y = 20, the
    // wall's two sides x = 0 and x = 2 and its arched top; the floor's side at x = 0 lies in the
    // wall's), 12 vertices (the bottom's 4, the floor top's 4, the arch's 4 ends) and so
    // 8 + 12 - 2 = 18 edges
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    let e = edge_at(&b, [2.0, 10.0, 2.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("{err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    let (k, brep) = common::kernel_copy(&b);
    // two faces not on a plane, the arch and the round (a round rolled on an edge is kept as
    // its net, as on a level wall: its support on that side is the edge's pipe, not a face),
    // and the arch's edge stays sharp between them: an edge of the result has those two faces
    let curved: Vec<_> = brep
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
            !matches!(
                surface.kind(),
                solidcore::surface::surface::SurfaceKind::Plane(_)
            )
        })
        .collect();
    assert_eq!(curved.len(), 2, "the arch and the round");
    let shared = brep.edge_list().iter().any(|&e| {
        let faces = solidcore::topology::edge::faces(&brep, e, None).unwrap();
        curved.iter().all(|f| faces.contains(f))
    });
    assert!(shared, "the arch and the round meet along the arch's edge");
    // no face is left on the wall's inner plane x = 2 below the edge
    let wall_left = brep.face_list().iter().any(|&f| {
        let bounds = solidcore::query::api_queries::face_bounding_box(&k, &brep, f, true).unwrap();
        bounds.max().x - bounds.min().x < 1e-9 && (bounds.min().x - 2.0).abs() < 1e-9
    });
    assert!(!wall_left, "the wall's inner face is consumed");
    let fill = arch_fill(z0, bump, r);
    let v = b.volume(1e-10).unwrap();
    assert!(
        (v - before - fill).abs() < 20.0 * 12.0 * 1e-5,
        "volume {v}, the L's {before} and the fill {fill}"
    );
}

/// The centre of the ball of radius `r` at the foot of [`arched_l`] whose wall contact or edge
/// contact is at the arch's parameter `s`: where the arch is at least `2 + r` high there, the
/// ball touches the wall's inner face x = 2 below it, its centre `(2 + r, Y(s), 2 + r)`; where it
/// is lower, the ball rides the arch's edge instead ([`arch_ball`]). The two agree where the arch
/// is `2 + r` high.
fn dip_ball(z0: f64, bump: f64, r: f64, s: f64) -> [f64; 3] {
    let (y, z, _, _) = arch(z0, bump, s);
    if z >= 2.0 + r {
        [2.0 + r, y, 2.0 + r]
    } else {
        arch_ball(z0, bump, r, s)
    }
}

/// The arch's parameters in (0, 1) where [`arch`] is `h` high, below and above its middle, for
/// an arch that dips below `h` there (`bump < 0`, `z0 > h > z0 + bump`): bisection of the
/// height, which falls from `z0` at 0 to `z0 + bump` at the middle.
fn arch_crossings(z0: f64, bump: f64, h: f64) -> [f64; 2] {
    let (mut lo, mut hi) = (0.0_f64, 0.5_f64);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if arch(z0, bump, mid).1 > h {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let s = 0.5 * (lo + hi);
    [s, 1.0 - s]
}

/// What the round of radius `r` at the foot of [`arched_l`] adds where the arch dips below the
/// round's rail on the wall (`2 + r` high) in its middle: over the floor between the wall and
/// the ball's contact line, the height of the balls' lower envelope above the floor,
/// `min_s zc - sqrt(r^2 - |(x, y) - (xc, yc)(s)|^2)` over the balls of [`dip_ball`], integrated
/// by Gauss-Legendre (48 nodes in y on each of the three stretches between the end faces and
/// the two points where the arch is `2 + r` high, 32 in x). Across the floor x runs as
/// `xf - r sin t` from the contact line `xf` (where the ball over y touches the floor) to the
/// wall, so the integrand stays smooth where a ball touches the wall. The minimum is found on a
/// scan of the balls refined by golden sections.
fn dip_fill(z0: f64, bump: f64, r: f64) -> f64 {
    let ball = |s: f64| dip_ball(z0, bump, r, s);
    // the ball whose centre is over y (yc falls from 20 to 0 as s runs from 0 to 1)
    let over = |y: f64| {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if ball(mid)[1] > y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let height = |x: f64, y: f64| {
        let low = |s: f64| {
            let c = ball(s);
            let d = r * r - (x - c[0]) * (x - c[0]) - (y - c[1]) * (y - c[1]);
            if d < 0.0 {
                f64::INFINITY
            } else {
                c[2] - d.sqrt()
            }
        };
        let n = 2000_u32;
        let step = 1.0 / f64::from(n);
        let best = (0..=n)
            .map(|i| f64::from(i) * step)
            .min_by(|a, b| low(*a).total_cmp(&low(*b)))
            .unwrap();
        let (mut a, mut b) = ((best - step).max(0.0), (best + step).min(1.0));
        let g = 0.5 * (5.0_f64.sqrt() - 1.0);
        for _ in 0..80 {
            let (c, d) = (b - g * (b - a), a + g * (b - a));
            if low(c) < low(d) {
                b = d;
            } else {
                a = c;
            }
        }
        low(0.5 * (a + b)) - 2.0
    };
    let [s1, s2] = arch_crossings(z0, bump, 2.0 + r);
    let (y1, y2) = (arch(z0, bump, s2).0, arch(z0, bump, s1).0);
    let (y_nodes, t_nodes) = (gauss_legendre(48), gauss_legendre(32));
    let mut total = 0.0;
    for (a, b) in [(0.0, y1), (y1, y2), (y2, 20.0)] {
        let (ym, yh) = (0.5 * (a + b), 0.5 * (b - a));
        for &(ty, wy) in &y_nodes {
            let y = ym + yh * ty;
            let xf = ball(over(y))[0];
            let t_max = ((xf - 2.0) / r).min(1.0).asin();
            let th = 0.5 * t_max;
            let mut row = 0.0;
            for &(tt, wt) in &t_nodes {
                let t = th * (1.0 + tt);
                let x = xf - r * t.sin();
                row += wt * height(x, y) * r * t.cos();
            }
            total += wy * yh * th * row;
        }
    }
    total
}

/// The oracle itself: where the arch stays above the rail (12 high at its ends, 11.5 at its
/// middle, the rail 11), the round touches the wall all along, and what it adds is the closed
/// form of a round in a square corner, `r^2 (1 - pi / 4)` times the 20 along y.
#[test]
fn the_dip_fill_oracle_is_the_square_corner_s_closed_form() {
    let r = 9.0;
    let closed = 20.0 * r * r * (1.0 - PI / 4.0);
    let fill = dip_fill(12.0, -0.5, r);
    assert!((fill - closed).abs() < 1e-9 * closed, "{fill} vs {closed}");
}

/// #16948 (part): a concave round whose rail leaves its face only partway, over a sharp convex
/// edge whose other face does not carry on as a plane, cylinder or cone (so no wall carried on
/// trims the round there), rolls on that edge between the two points where the rail reaches
/// it, as a round wider than its face does all along
/// (`a_round_wider_than_an_arched_wall_rolls_on_its_curved_top_edge`). The wall of
/// [`arched_l`] is 12 high at its ends and dips to 10 at its middle ([`arch`] with `bump` -2);
/// rounded R9 at its foot, the rail on the wall runs 11 high, so it leaves the wall where the
/// arch is lower than that, between y = 4.59 and 15.41. It was refused (the rail leaves the face
/// it rolls on), and still is unless the caller asks for the ride ([`EdgeOverflow::RideEdges`]).
/// Then the ball touches the wall from each end face to where the arch is 11 high, and rides the
/// arch's edge between, which stays sharp: an edge between the arch and the round.
///
/// The round is built in three pieces, each a face, split at the ball's sections at T1 and T2
/// (where the arch is 11 high): on the wall from y = 0 to T1, on the edge from T1 to T2, on the
/// wall from T2 to y = 20. The wall's inner face keeps what lies above the rail where the arch is
/// higher, two faces, one at each end. So 12 faces: the L's 8, the wall's second piece and the
/// round's three. 18 vertices: the L's 12 less the foot edge's two ends, the round's end
/// sections' four ends (11 up the wall, 11 out on the floor), T1 and T2 on the arch's edge, and
/// the two sections' ends on the floor. 28 edges: the L's 18 less the foot edge, the two end
/// sections, the rail on the wall in two (each end face to T1 or T2), the rail on the floor in
/// three, the arch's edge in three (split at T1 and T2) and the two sections: 18 - 28 + 12 = 2.
///
/// The two pieces on the wall carry their procedural definitions. The middle piece contains
/// the arc midpoints of the balls touching the floor and the arch's edge at three stations.
///
/// Valid at every level, one solid, the volume the L's plus [`dip_fill`] within the fit's bound
/// (the solver's 1e-5 over the round's face of about 20 x 14). At R9 and at R8.5 (rail 10.5
/// high, off the wall between y = 6.34 and 13.66).
#[test]
fn a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there() {
    fixes();
    for r in [9.0, 8.5] {
        dipping_arch_round(&arched_l(12.0, -2.0), -2.0, r);
    }
}

/// [`a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there`] on the same solid with its
/// wall drawn the other way round, as a sketch in the app draws it: the arch's edge then runs the
/// other way along the round, and the rail meets its crossings in the other order.
#[test]
fn a_round_rolls_partway_on_a_dipping_arch_drawn_the_other_way_round() {
    fixes();
    for r in [9.0, 8.5] {
        dipping_arch_round(&arched_l_run(12.0, -2.0, true), -2.0, r);
    }
}

/// [`a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there`] on the same solid written to a
/// record and read back, as the app hands a body from one step to the next: a line edge is then
/// an unbounded line cut to the edge's interval. The rail's crossings with the arch's edge are
/// told apart by the edge's length, not the line's.
#[test]
fn a_round_past_a_dipping_arch_read_from_a_record_rolls_partway_on_its_edge() {
    fixes();
    let (record, _) = arched_l(12.0, -2.0).to_record().unwrap();
    for r in [9.0, 8.5] {
        let (b, _) = Body::from_record(&record, true).unwrap();
        dipping_arch_round(&b, -2.0, r);
    }
}

/// [`a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there`] where the arch dips only 0.2
/// and 0.05 under the rail: seen from the edge, the ball's centre turns off the wall's normal by
/// at most asin(0.2 / 9) = 1.27 degrees and asin(0.05 / 9) = 0.32 degrees, at the middle, and by
/// less toward the crossings, where the ball touches the wall as well. It rides the edge there as
/// it does over a deeper dip.
#[test]
fn a_round_rolls_partway_on_an_arch_that_dips_just_under_its_rail() {
    fixes();
    for bump in [-1.2, -1.05] {
        for reversed in [false, true] {
            dipping_arch_round(&arched_l_run(12.0, bump, reversed), bump, 9.0);
        }
    }
}

/// The inner and the outer radius of [`dipping_ring_wall`].
const RING: [f64; 2] = [32.36, 34.36];

/// The part x > 10 of a ring wall of the radii [`RING`] on a disc floor of radius 59.36, 2 high,
/// its top cut along x by a cubic that dips from 11.34 at y = +-35.05 to 9.2 at y = 0.
fn dipping_ring_wall() -> Body {
    use solidcore_ops::sweep::{extrude, Curve as Path, DraftCorner};
    let cylinder = |r: f64, z: f64, h: f64| make_cylinder([0.0, 0.0, z], r, h).unwrap();
    let joined = |a, b, op| boolean(a, b, op).unwrap().unwrap();
    let mut body = joined(
        cylinder(59.36, 0.0, 2.0),
        cylinder(RING[1], 0.0, 20.0),
        BooleanOp::Union,
    );
    body = joined(body, cylinder(RING[0], 2.0, 30.0), BooleanOp::Subtract);
    let beside = make_box([-200.0, -100.0, -5.0], [210.0, 200.0, 60.0]).unwrap();
    body = joined(body, beside, BooleanOp::Subtract);
    // y is linear in the curve's parameter: the points lie at the knots' averages
    let points = [
        (0.0, 11.34),
        (1.0 / 3.0, 11.24),
        (1.0, 11.03),
        (2.0, 10.27),
        (3.0, 9.51),
        (4.0, 9.1),
        (5.0, 9.51),
        (6.0, 10.27),
        (7.0, 11.03),
        (8.0 - 1.0 / 3.0, 11.24),
        (8.0, 11.34),
    ]
    .iter()
    .map(|&(u, z)| [0.0, 35.05 * (u / 4.0 - 1.0), z, 1.0])
    .collect();
    let mut above = vec![Path::Nurbs {
        degree: 3,
        points,
        knots: vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 8.0, 8.0, 8.0,
        ],
    }];
    let corners = [
        [0.0, 35.05, 11.34],
        [0.0, 35.05, 30.0],
        [0.0, -35.05, 30.0],
        [0.0, -35.05, 11.34],
    ];
    above.extend(corners.windows(2).map(|ends| Path::Line {
        start: ends[0],
        end: ends[1],
    }));
    let above = extrude(
        &above,
        [1.0, 0.0, 0.0],
        80.0,
        0.0,
        DraftCorner::Tangent,
        true,
    )
    .unwrap();
    joined(body, above, BooleanOp::Subtract)
}

/// The edge of [`dipping_ring_wall`] between the wall of radius `rho` and the floor.
fn ring_foot(b: &Body, rho: f64) -> usize {
    edge_at(b, [rho * 0.8, rho * 0.6, 2.0])
}

/// A round along a curved wall whose top dips below the round's rail in its middle rolls on the
/// top edge there, inside the wall and outside it. The fills are the integrals of the balls'
/// lower envelope over the floor, worked out outside the kernel in polar coordinates
/// (Gauss-Legendre, 8 nodes in each piece of 4.5 degrees and 48 across it): the ball over the
/// edge at height z touches it at sqrt(r^2 - (2 + r - z)^2) across the edge.
///
/// Neither the refusal nor the ride drops points on a surface that collapses there. The ride
/// outside was refused once, and left the solver on the edge's pipe moved in onto the edge: the
/// search for the radius that fits then built curves of that pipe anew at every step
/// ([`singular_inversions`](solidcore_ops::fuel::singular_inversions)), 167,404 of them at R7.39.
#[test]
fn a_round_along_a_dipping_ring_wall_rolls_partway_on_its_edge() {
    fixes();
    for (rho, r, fill) in [
        (RING[0], 8.09, 1_056.957_99),
        (RING[1], 8.09, 1_305.704_10),
        (RING[1], 7.39, 1_088.271_70),
    ] {
        let b = dipping_ring_wall();
        assert_eq!(b.counts().unwrap(), [11, 27, 18]);
        let before = b.volume(1e-10).unwrap();
        let work = solidcore_ops::fuel::singular_inversions();
        ride_after_refusal(&b, &[ring_foot(&b, rho)], r);
        let work = solidcore_ops::fuel::singular_inversions() - work;
        assert!(work <= 100, "R{r} at the wall of radius {rho}: {work}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "R{r}, wall of radius {rho}: {report}");
        assert_eq!(b.solid_count().unwrap(), 1);
        assert_eq!(b.counts().unwrap(), [14, 34, 22]);
        let added = b.volume(1e-10).unwrap() - before;
        assert!(
            (added - fill).abs() < 0.01,
            "R{r}, wall of radius {rho}: {added}, not {fill}"
        );
    }
}

/// Rounds `edges` of `b` by `r` rolling on the sharp edge the rail leaves its face across
/// ([`EdgeOverflow::RideEdges`]), after checking that this is asked for: without it the round is
/// refused, the body stays as it is, and [`edge_rides_left`] says that a ride was left out.
fn ride_after_refusal(b: &Body, edges: &[usize], r: f64) {
    let counts = b.counts().unwrap();
    let left = edge_rides_left();
    let refused = blend(b, Blend::Round, edges, &[r], &[], Corners::Filled);
    assert!(
        matches!(refused, Err(Error::TooLarge { .. })),
        "R{r} without the ride: {refused:?}"
    );
    assert_eq!(b.counts().unwrap(), counts);
    assert!(edge_rides_left() > left, "R{r}: the ride left out is noted");
    let riding = BlendOptions {
        edge_overflow: EdgeOverflow::RideEdges,
        ..BlendOptions::default()
    };
    blend_with(b, Blend::Round, edges, &[r], &[], Corners::Filled, riding)
        .unwrap_or_else(|err| panic!("R{r}: {err:?}"));
}

/// [`a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there`] at radius `r` on `b`, an
/// [`arched_l`] 12 high whose arch dips by `-bump`.
fn dipping_arch_round(b: &Body, bump: f64, r: f64) {
    use solidcore::intersect::point_class::PointClassType;
    use solidcore::query::api_queries::{
        edge_closest_point, face_bounding_box, face_classify_uv, surface_closest_point,
    };
    use solidcore::Vec3;

    const FIT: f64 = 1e-5;
    let z0 = 12.0;
    let before = b.volume(1e-10).unwrap();
    // the L of `a_round_wider_than_an_arched_wall_rolls_on_its_curved_top_edge`
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    ride_after_refusal(b, &[edge_at(b, [2.0, 10.0, 2.0])], r);
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.counts().unwrap(), [12, 28, 18], "R{r}, dip {bump}");
    let (k, mut brep) = common::kernel_copy(b);
    // the arch's edge stays an edge at its middle, between the arch and the round: neither of
    // its faces is a plane. The edge there is the rail the round's piece on the edge's pipe was
    // traced to, so it lies on the arch's edge within the solver's fit (1e-5) and twice the
    // edge's own tolerance, the bound a rail rolled onto an edge is accepted on (the roll-over's
    // `rail_on_edge`), not exactly
    let (y_mid, z_mid, _, _) = arch(z0, bump, 0.5);
    let q = Vec3::new(2.0, y_mid, z_mid);
    let (middle, gap) = brep
        .edge_list()
        .iter()
        .map(|&e| {
            let d = edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance;
            (e, d)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let zone = solidcore::topology::edge::tolerance(&brep, middle).unwrap();
    assert!(
        gap < FIT + 2.0 * zone,
        "the arch's middle is {gap} from the nearest edge (its tolerance {zone})"
    );
    let faces = solidcore::topology::edge::faces(&brep, middle, None).unwrap();
    assert_eq!(faces.len(), 2, "the arch's edge is an edge of two faces");
    assert!(
        faces.iter().all(|&f| !matches!(
            brep.face(f).unwrap().surface.as_ref().unwrap().kind(),
            solidcore::surface::surface::SurfaceKind::Plane(_)
        )),
        "the arch's edge lies between the arch and the round"
    );
    // The arch extends back to x = 0. The ridden face is on the x >= 2 side of the edge.
    let ridden = faces
        .into_iter()
        .find(|&f| face_bounding_box(&k, &brep, f, true).unwrap().min().x > 1.0)
        .expect("the round lies on the floor side of the arch's edge");
    let defined = brep
        .face_list()
        .iter()
        .filter(|&&f| {
            f != ridden
                && brep
                    .face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap()
                    .procedural_blend()
                    .is_some()
        })
        .count();
    assert_eq!(
        defined, 2,
        "R{r}: the two pieces on the wall carry their definition"
    );

    let [start, end] = arch_crossings(z0, bump, 2.0 + r);
    for fraction in [0.25, 0.5, 0.75] {
        let s = start + fraction * (end - start);
        let (y, z, _, _) = arch(z0, bump, s);
        let center = Vec3::from_array(arch_ball(z0, bump, r, s));
        // The sum of the radii to the edge and floor contacts bisects the section's arc.
        let bisector = Vec3::new(2.0, y, z) - center - Vec3::Z * r;
        let expected = center + bisector * (r / bisector.length());
        let surface = brep.face(ridden).unwrap().surface.as_ref().unwrap();
        let hit = surface_closest_point(&k, surface, expected).unwrap();
        let gap = hit.closest.distance;
        // both contacts are within the bound the rail on the edge is held to above; an arc of
        // radius r over at most 90 degrees whose ends move by that moves at its middle by at
        // most the bound over cos 45
        assert!(
            gap < (FIT + 2.0 * zone) * std::f64::consts::SQRT_2,
            "R{r}, s={s}: arc midpoint misses by {gap}"
        );
        assert_eq!(
            face_classify_uv(&k, &mut brep, ridden, hit.uvs[0]).unwrap(),
            PointClassType::Face,
            "R{r}, s={s}: arc midpoint lies inside the ridden face's trims"
        );
    }
    let fill = dip_fill(z0, bump, r);
    let v = b.volume(1e-10).unwrap();
    assert!(
        (v - before - fill).abs() < 20.0 * 14.0 * FIT,
        "volume {v}, the L's {before} and the fill {fill}"
    );
}

/// A hub, a cylinder of radius `radius` about z standing on a level face, and that face's edge
/// that runs tangentially into the hub's foot at V: `edge(s)` is the edge's point and tangent in
/// the face's plane, from V at `s = 0`. Heights are above the face.
struct Foot<'a> {
    radius: f64,
    edge: &'a dyn Fn(f64) -> [[f64; 2]; 2],
}

impl Foot<'_> {
    /// The ball of radius `r` that touches the hub and rides the edge at `s`: the edge's point,
    /// the ball's centre and its contact with the hub. The centre lies in the plane through the
    /// edge's point square to the edge, `radius + r` from the axis and `r` from that point, above
    /// the face.
    fn ball(&self, r: f64, s: f64) -> [[f64; 3]; 3] {
        let [e, t] = (self.edge)(s);
        // the unit normal of the edge in the plane, away from the hub
        let l = t[0].hypot(t[1]);
        let n = [t[1] / l, -t[0] / l];
        let n = if n[0] * e[0] + n[1] * e[1] < 0.0 {
            [-n[0], -n[1]]
        } else {
            n
        };
        let reach = self.radius + r;
        let along = e[0] * n[0] + e[1] * n[1];
        let out = -along + (along * along - (e[0] * e[0] + e[1] * e[1] - reach * reach)).sqrt();
        let c = [
            e[0] + out * n[0],
            e[1] + out * n[1],
            (r * r - out * out).max(0.0).sqrt(),
        ];
        let k = self.radius / reach;
        [[e[0], e[1], 0.0], c, [c[0] * k, c[1] * k, c[2]]]
    }

    /// Where in `(0, far)` the ball of radius `r` rolling on the hub and the face meets the edge:
    /// its contact line on the face is the circle of radius `radius + r` about the axis.
    fn leaves(&self, r: f64, far: f64) -> f64 {
        let (mut lo, mut hi) = (0.0_f64, far);
        for _ in 0..200 {
            let s = 0.5 * (lo + hi);
            let [e, _] = (self.edge)(s);
            if e[0].hypot(e[1]) < self.radius + r {
                lo = s;
            } else {
                hi = s;
            }
        }
        0.5 * (lo + hi)
    }

    /// What the round of radius `r` adds per radian about the axis where its ball rolls on the
    /// face: the section, `r - r cos t` high at `radius + r - r sin t` from the axis.
    fn turned(&self, r: f64) -> f64 {
        gauss_legendre(32)
            .iter()
            .map(|&(x, w)| {
                let t = 0.25 * PI * (1.0 + x);
                0.25 * PI * w * (r - r * t.cos()) * (self.radius + r - r * t.sin()) * r * t.cos()
            })
            .sum()
    }

    /// What it adds where the ball rides the edge, from V to `leaves`: the fill lies under the arcs
    /// from the edge to the hub, `z |d(x, y) / d(s, u)|` over the arcs' points, `s` along the edge
    /// and `u` along the arc, which shrinks to nothing at V. By Gauss-Legendre, the derivatives by
    /// central differences.
    fn ridden(&self, r: f64, leaves: f64) -> f64 {
        let point = |s: f64, u: f64| -> [f64; 3] {
            let [e, c, q] = self.ball(r, s);
            let (a, b) = (
                [0, 1, 2].map(|i| e[i] - c[i]),
                [0, 1, 2].map(|i| q[i] - c[i]),
            );
            let dot: f64 = (0..3).map(|i| a[i] * b[i]).sum();
            let w = (dot / (r * r)).clamp(-1.0, 1.0).acos();
            let (ka, kb) = (((1.0 - u) * w).sin() / w.sin(), (u * w).sin() / w.sin());
            [0, 1, 2].map(|i| c[i] + ka * a[i] + kb * b[i])
        };
        let nodes = gauss_legendre(32);
        let (ds, du) = (1e-6 * leaves, 1e-5);
        let mut total = 0.0;
        for &(x, wx) in &nodes {
            let s = 0.5 * leaves * (1.0 + x);
            for &(y, wy) in &nodes {
                let u = 0.5 * (1.0 + y);
                let (s0, s1) = (point(s - ds, u), point(s + ds, u));
                let (u0, u1) = (point(s, u - du), point(s, u + du));
                let along = [0, 1].map(|i| (s1[i] - s0[i]) / (2.0 * ds));
                let across = [0, 1].map(|i| (u1[i] - u0[i]) / (2.0 * du));
                let plan = (along[0] * across[1] - along[1] * across[0]).abs();
                total += wx * wy * 0.25 * leaves * point(s, u)[2] * plan;
            }
        }
        total
    }
}

/// The oracle itself, on a hub of radius 10 whose face's edge is `x = -(10 + s^2 / 20)`, `y = s`:
/// a quarter turn of the fill, against the lower envelope of the balls worked out outside the
/// kernel (3,000 balls, 260 rays of 40 points), which lies below it by its grid only.
#[test]
fn the_fading_round_s_oracle_agrees_with_its_balls_lower_envelope() {
    let edge = |s: f64| [[-(10.0 + 0.05 * s * s), s], [-0.1 * s, 1.0]];
    let foot = Foot {
        radius: 10.0,
        edge: &edge,
    };
    for (r, envelope) in [(2.0, 11.725_532_7), (1.0, 3.021_104_3), (0.5, 0.776_234_3)] {
        let leaves = foot.leaves(r, 14.0);
        let [_, c, _] = foot.ball(r, leaves);
        let from_v = c[1].atan2(-c[0]);
        let fill = foot.turned(r) * (0.5 * PI - from_v) + foot.ridden(r, leaves);
        assert!((fill - envelope).abs() < 1e-5, "R{r}: {fill} vs {envelope}");
    }
}

/// The part #16948 reports, built again from its own dimensions: a cylinder of radius 22.5 with an
/// arm 18 wide and 7.5 high, the arm's long top edges cut 7.5 down at 30 degrees, the cylinder's
/// bottom rim 7.5 up at 40 degrees, and the two concave edges between those cuts rounded R15. The
/// arm's top is 7.5 high, where the cylinder's cut ends too, so each R15 round's edge on it runs
/// tangentially into the cylinder's foot, at (17.819, +-13.738, 7.5).
fn reported_part() -> Body {
    use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
    let hub = make_cylinder([0.0, 0.0, 0.0], 22.5, 30.0).unwrap();
    let arm = make_box([0.0, -9.0, 0.0], [110.0, 18.0, 7.5]).unwrap();
    let b = boolean(hub, arm, BooleanOp::Union).unwrap().unwrap();
    let up = [0.0, 0.0, 1.0];
    let cut = |edges: &[usize], degrees: f64| {
        let second = ChamferSecond::Angle(degrees.to_radians());
        chamfer_sides_facing(&b, edges, 7.5, second, up).unwrap();
    };
    cut(
        &[
            edge_at(&b, [65.0, -9.0, 0.0]),
            edge_at(&b, [65.0, 9.0, 0.0]),
        ],
        30.0,
    );
    cut(&[edge_at(&b, [-22.5, 0.0, 0.0])], 40.0);
    let between =
        [-1.0, 1.0].map(|side| nearest_edge(&b, [18.097_058_6, side * 6.827_108_47, 3.736_441_47]));
    blend(&b, Blend::Round, &between, &[15.0], &[], Corners::Filled).unwrap();
    b
}

/// Only a round that has a ball to start a ride with is noted as one a ride may build, so that a
/// caller asks again for no other: the cylinder's foot is one at every size that fits, and a foot
/// too large for any ball on the arm's edge is none. The upright edge of a block beside a rounded
/// top edge is none either: the R5 round's end arc runs on from it tangentially just as the arm's
/// outer edge does from the foot, but the edge is convex, and the arc falls away behind its other
/// face.
#[test]
fn only_a_round_with_a_ball_to_start_a_ride_with_is_noted() {
    use solidcore::blend::ride_to_point::may_ride_to_a_point;
    fixes();
    let b = reported_part();
    let picks = [0.2_f64, 0.52, -0.2, -0.52]
        .map(|a| nearest_edge(&b, [22.5 * a.cos(), 22.5 * a.sin(), 7.5]));
    let (k, brep) = common::kernel_copy(&b);
    let foot = picks.map(|i| brep.edge_list()[i]);
    for (r, may) in [(0.5, true), (3.0, true), (200.0, false)] {
        let noted = may_ride_to_a_point(&k, &brep, &foot, &[r; 4]).unwrap();
        assert_eq!(noted, may, "R{r}");
    }

    let b = make_box([0.0, 0.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let top = edge_at(&b, [30.0, 40.0, 20.0]);
    blend(&b, Blend::Round, &[top], &[5.0], &[], Corners::Filled).unwrap();
    let (k, brep) = common::kernel_copy(&b);
    let upright = brep.edge_list()[edge_at(&b, [60.0, 40.0, 8.0])];
    for r in [1.0, 7.0] {
        assert!(
            !may_ride_to_a_point(&k, &brep, &[upright], &[r]).unwrap(),
            "R{r} on the upright edge"
        );
    }
}

/// How many faces of `b` lie on an exact surface of revolution: a round between a plane and a
/// cylinder upright on it is one, a quarter circle turned about the cylinder's axis.
fn turned_rounds(b: &solidcore::Brep) -> usize {
    use solidcore::surface::surface::SurfaceKind;
    b.face_list()
        .iter()
        .filter(|&&f| {
            let surface = b.face(f).unwrap().surface.as_ref().unwrap();
            matches!(surface.kind(), SurfaceKind::SurfOfRevolution(_))
        })
        .count()
}

/// The edge of `b` nearest `p`, within 1e-5 of it.
fn nearest_edge(b: &Body, p: [f64; 3]) -> usize {
    let (k, brep) = common::kernel_copy(b);
    let q = solidcore::Vec3::from_array(p);
    let (at, gap) = brep
        .edge_list()
        .iter()
        .map(|&e| {
            solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
        })
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(gap < 1e-5, "no edge at {p:?}: the nearest is {gap} away");
    at
}

/// #16948: the reported fillet, the cylinder's foot on the arm's top picked whole, at the
/// reported 2 mm, at 1 and 0.5 mm, and at 3 mm, where the ball leaves the arm's top before the
/// last of the foot's edges begins, so that edge is ridden whole. At both its ends the arm's top
/// closes to a point between the foot and the R15 round's edge, so no ball fits on it near there,
/// at any radius, and the fillet was refused. The wall below that edge falls back under it, so it
/// cannot be carried on up to end the round either. The round fits all the same: where its contact
/// line reaches the edge, the ball rides the edge up to the point, and the round fades to nothing
/// there.
///
/// Its volume is the part's plus the section turned from one ride to the other and the two rides,
/// each worked out from the R15 round's edge as the part has it before the fillet.
///
/// The part has 10 faces: the cylinder's top, wall and cut, the bottom, the arm's top, end and
/// two cuts, and the R15 rounds. The foot is four edges, split at y = +-9 and at the wall's seam
/// (y = 0), and each side's ride splits one more off, so the round is six faces. Between them lie
/// five sections, with two vertices each; the foot's three inner vertices go and its two end
/// points stay: 16 + 10 - 3 = 23 vertices and 16 faces, so 37 edges. That holds at 3 mm too, the
/// split then in the edge before the last. The pieces that roll on the arm's top are exact
/// surfaces of revolution: four, and two at 3 mm, where the last edges are ridden whole.
#[test]
fn the_reported_cylinder_s_foot_is_rounded_to_both_its_points() {
    use solidcore::intersect::point_class::PointClassType;
    use solidcore::query::api_queries::{face_classify_uv, surface_closest_point};
    use solidcore::surface::surface::SurfaceKind;
    fixes();
    let b = reported_part();
    let before = b.volume(1e-10).unwrap();
    // the foot's four edges, two on each side of y = 0
    let picks = [0.2_f64, 0.52, -0.2, -0.52]
        .map(|a| nearest_edge(&b, [22.5 * a.cos(), 22.5 * a.sin(), 7.5]));
    assert_eq!(b.counts().unwrap(), [10, 24, 16]);
    // the R15 round's edge on the arm's top, from V outward
    let (k, brep) = common::kernel_copy(&b);
    assert_eq!(turned_rounds(&brep), 0);
    let v = solidcore::Vec3::new(17.819_088_971_6, 13.737_906_253_2, 7.5);
    let (curve, ivl, at_start) = brep
        .edge_list()
        .iter()
        .enumerate()
        .filter(|(i, _)| !picks.contains(i))
        .find_map(|(_, &e)| {
            let curve = solidcore::topology::edge::curve(&brep, e).unwrap()?.clone();
            let ivl = solidcore::topology::edge::interval(&brep, e).unwrap();
            let [a, z] = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
            let level = (a.z - 7.5).abs() < 1e-6 && (z.z - 7.5).abs() < 1e-6;
            let out = |p: solidcore::Vec3| p.x.hypot(p.y) > 22.6;
            if level && a.distance(v) < 1e-4 && out(z) {
                Some((curve, ivl, true))
            } else if level && z.distance(v) < 1e-4 && out(a) {
                Some((curve, ivl, false))
            } else {
                None
            }
        })
        .expect("the R15 round's edge on the arm's top");
    let rim = |s: f64| {
        let t = ivl.evaluate(if at_start { s } else { 1.0 - s });
        let d = curve.evaluate(&k, t, 1, true, true).unwrap();
        let along = if at_start { d[1] } else { -d[1] };
        [[d[0].x, d[0].y], [along.x, along.y]]
    };
    let foot = Foot {
        radius: 22.5,
        edge: &rim,
    };
    // each radius with what it adds worked out apart from the kernel, the R15 round's edge from
    // the ball between the arm's and the cylinder's cuts
    for (r, own) in [
        (3.0, 43.041_642_7),
        (2.0, 20.051_054_4),
        (1.0, 5.356_012_1),
        (0.5, 1.406_127_4),
    ] {
        let c = b.copy().unwrap();
        let left = edge_rides_left();
        let refused = blend(&c, Blend::Round, &picks, &[r], &[], Corners::Filled);
        assert!(refused.is_err(), "R{r} is built without the ride");
        assert_eq!(c.counts().unwrap(), [10, 24, 16]);
        assert!(edge_rides_left() > left, "R{r}: the ride left out is noted");
        let riding = BlendOptions {
            edge_overflow: EdgeOverflow::RideEdges,
            ..BlendOptions::default()
        };
        blend_with(&c, Blend::Round, &picks, &[r], &[], Corners::Filled, riding)
            .unwrap_or_else(|err| panic!("R{r}: {err:?}"));
        let report = c.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "R{r}: {report}");
        assert_eq!(c.solid_count().unwrap(), 1);
        assert_eq!(c.counts().unwrap(), [16, 37, 23], "R{r}");
        assert_eq!(c.to_record().unwrap().0.shells.len(), 1, "R{r}");
        let leaves = foot.leaves(r, 1.0);
        let [_, at, _] = foot.ball(r, leaves);
        let fill = 2.0 * (foot.turned(r) * at[1].atan2(at[0]) + foot.ridden(r, leaves));
        let added = c.volume(1e-10).unwrap() - before;
        assert!((fill - own).abs() < 1e-4, "R{r}: {fill}, not {own}");
        // the fit's bound over the round, at most a quarter circle wide along the foot
        let bound = 1e-5 * 0.5 * PI * r * 1.4 * (22.5 + r);
        assert!(
            (added - fill).abs() < bound,
            "R{r}: adds {added}, not {fill}"
        );
        let (k, mut brep) = common::kernel_copy(&c);
        let on_the_top = if r > 2.5 { 2 } else { 4 };
        assert_eq!(
            turned_rounds(&brep),
            on_the_top,
            "R{r}: the pieces whose ball stays on the arm's top are exact"
        );
        // three of the balls that ride, on each side: the middle of each one's arc lies on a net,
        // as only the ridden pieces and the R15 rounds are. Within the solver's fit here (1e-4, ten times what the R15 round's edges are known to)
        // and twice the tolerance of the edges that face has, times 1 / cos 45: the middle of an
        // arc of at most 90 degrees moves by at most that where its ends move by it
        for (part, side) in [0.25, 0.5, 0.75]
            .iter()
            .flat_map(|&p| [(p, 1.0), (p, -1.0)])
        {
            let [on, centre, hub] = foot.ball(r, part * leaves);
            let half = [0, 1, 2].map(|i| on[i] + hub[i] - 2.0 * centre[i]);
            let l = half.iter().map(|x| x * x).sum::<f64>().sqrt();
            let q = [0, 1, 2].map(|i| centre[i] + half[i] * r / l);
            let q = solidcore::Vec3::new(q[0], side * q[1], q[2] + 7.5);
            let holding: Vec<_> = brep
                .face_list()
                .to_vec()
                .into_iter()
                .filter(|&f| {
                    let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
                    let net = matches!(surface.kind(), SurfaceKind::BSpline(_));
                    let hit = surface_closest_point(&k, surface, q).unwrap();
                    let zone = solidcore::topology::face::p4::edges(&brep, f, None, false, None)
                        .unwrap()
                        .into_iter()
                        .map(|e| solidcore::topology::edge::tolerance(&brep, e).unwrap())
                        .fold(0.0, f64::max);
                    net && hit.closest.distance < (1e-4 + 2.0 * zone) * std::f64::consts::SQRT_2
                        && face_classify_uv(&k, &mut brep, f, hit.uvs[0]).unwrap()
                            == PointClassType::Face
                })
                .collect();
            assert_eq!(
                holding.len(),
                1,
                "R{r} at {part}, side {side}: the ridden pieces that hold {q:?}"
            );
        }
    }
}

/// #16948: picked alone, the last of the foot's edges at 3 mm has no ride: the ball leaves the arm's
/// top before that edge begins, and no edge of the round goes on to where it does. The round is
/// refused with the ride asked for as without it, and the part is left as it was.
#[test]
fn a_ride_that_starts_before_the_picked_edges_is_refused() {
    fixes();
    let b = reported_part();
    let last = nearest_edge(&b, [22.5 * 0.52_f64.cos(), 22.5 * 0.52_f64.sin(), 7.5]);
    let before = b.volume(1e-10).unwrap();
    for edge_overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RideEdges] {
        let options = BlendOptions {
            edge_overflow,
            ..BlendOptions::default()
        };
        let made = blend_with(
            &b,
            Blend::Round,
            &[last],
            &[3.0],
            &[],
            Corners::Filled,
            options,
        );
        assert!(made.is_err(), "{edge_overflow:?}: built");
        assert_eq!(b.counts().unwrap(), [10, 24, 16]);
        assert_eq!(b.volume(1e-10).unwrap().to_bits(), before.to_bits());
    }
}

/// A hub of radius 10 through an arm 3 thick whose flank `x = -(10 + y^2 / 20)` runs tangentially
/// into it: the arm's top closes to a point between the foot and the flank's edge, as on
/// [`reported_part`], but the flank's wall is upright and carries on above the top. It ends the
/// round itself, which builds without a ride ([`EdgeOverflow::KeepEdges`]), and asking for rides
/// changes nothing on it.
#[test]
fn a_round_the_flank_s_wall_ends_keeps_its_result_where_rides_are_asked_for() {
    use solidcore_ops::sweep::{extrude, Curve as Path, DraftCorner};
    fixes();
    let corners = [
        [-10.0, 0.0, -3.0],
        [0.0, 0.0, -3.0],
        [0.0, 14.0, -3.0],
        [-19.8, 14.0, -3.0],
    ];
    let mut profile: Vec<Path> = corners
        .windows(2)
        .map(|ends| Path::Line {
            start: ends[0],
            end: ends[1],
        })
        .collect();
    profile.push(Path::Nurbs {
        degree: 2,
        points: vec![
            [-19.8, 14.0, -3.0, 1.0],
            [-10.0, 7.0, -3.0, 1.0],
            [-10.0, 0.0, -3.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    });
    let up = [0.0, 0.0, 1.0];
    let arm = extrude(&profile, up, 3.0, 0.0, DraftCorner::Tangent, true).unwrap();
    let beside = make_box([0.0, -20.0, -5.0], [30.0, 40.0, 20.0]).unwrap();
    let hub = make_cylinder([0.0, 0.0, -3.0], 10.0, 11.0).unwrap();
    let hub = boolean(hub, beside, BooleanOp::Subtract).unwrap().unwrap();
    let b = boolean(hub, arm, BooleanOp::Union).unwrap().unwrap();
    assert_eq!(b.counts().unwrap(), [7, 15, 10]);
    let at = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let foot = edge_at(&b, [-at, at, 0.0]);
    let [kept, ridden] = [EdgeOverflow::KeepEdges, EdgeOverflow::RideEdges].map(|edge_overflow| {
        let c = b.copy().unwrap();
        let options = BlendOptions {
            edge_overflow,
            ..BlendOptions::default()
        };
        blend_with(
            &c,
            Blend::Round,
            &[foot],
            &[2.0],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap();
        let report = c.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{edge_overflow:?}: {report}");
        (c.counts().unwrap(), c.volume(1e-10).unwrap().to_bits())
    });
    assert_eq!(kept, ridden);
}

fn edge_contact_section(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    r * c - (c * (r - h) + r * r * (c / r).asin()) / 2.0
}

fn rib_on_plate(h: f64) -> Body {
    let p = make_box([-10.0, -10.0, -2.0], [20.0, 20.0, 2.0]).unwrap();
    let w = make_box([-1.0, -10.0, 0.0], [2.0, 20.0, h]).unwrap();
    boolean(p, w, BooleanOp::Union).unwrap().unwrap()
}

/// Concave rounds past a rib's top edge extend their trace to their rails, roll onto both edges
/// when both sides of a narrow rib are selected (`!lone`), and end cleanly on the end faces.
#[test]
fn concave_round_on_rib_rolls_onto_sharp_top_edges() {
    fixes();
    let opts = BlendOptions {
        turn: solidcore_ops::Turn::Mitre,
        ..Default::default()
    };
    for r in [1.02, 1.25, 2.0, 5.0] {
        let b = rib_on_plate(1.0);
        let e = edge_at(&b, [1.0, 0.0, 0.0]);
        blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, opts).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "single wall r={r}: {report}");
        let want = 840.0 + 20.0 * edge_contact_section(r, 1.0);
        let vol = b.volume(1e-9).unwrap();
        assert!(
            (vol - want).abs() < 1e-7,
            "single wall r={r}: got {vol}, want {want}"
        );
    }
    // Both edges of the rib selected together (`!lone`, `Apart::Clear`).
    {
        let b = rib_on_plate(1.0);
        let e0 = edge_at(&b, [1.0, 0.0, 0.0]);
        let e1 = edge_at(&b, [-1.0, 0.0, 0.0]);
        blend_with(
            &b,
            Blend::Round,
            &[e0, e1],
            &[1.25],
            &[],
            Corners::Filled,
            opts,
        )
        .unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "both edges: {report}");
        let want = 840.0 + 40.0 * edge_contact_section(1.25, 1.0);
        let vol = b.volume(1e-9).unwrap();
        assert!(
            (vol - want).abs() < 1e-7,
            "both edges: got {vol}, want {want}"
        );
    }
}

/// Concave rounds past a leaning rib, beneath a curved top face (with normalized sweep UVs),
/// and between curved cylindrical walls (requiring spine extension of the edge support pipe)
/// all roll onto the sharp top edge cleanly.
#[test]
fn concave_round_edge_contact_variants_and_l_wall() {
    fixes();
    let opts = BlendOptions {
        turn: solidcore_ops::Turn::Mitre,
        ..Default::default()
    };
    // Leaning rib (80° wall, height 0.4121759, r = 2.0).
    {
        let (theta, h, r) = (80.0_f64, 0.4121759_f64, 2.0_f64);
        let d = h / theta.to_radians().tan();
        let p = make_box([-10.0, -10.0, -2.0], [20.0, 20.0, 2.0]).unwrap();
        let w = common::built(|k| {
            use solidcore::curve::curve::Curve as KCurve;
            use solidcore::math::{Point3, Vec3};
            use solidcore::primitive::api_curves::create_line_segment;
            use solidcore::sweep::api_brep::create_linear_sweep;
            let pts = [
                Point3::new(-1.5, 10.0, 0.0),
                Point3::new(1.5, 10.0, 0.0),
                Point3::new(1.5 - d, 10.0, h),
                Point3::new(-1.5 + d, 10.0, h),
            ];
            let l0 = KCurve::from(create_line_segment(pts[0], pts[1]).unwrap());
            let l1 = KCurve::from(create_line_segment(pts[1], pts[2]).unwrap());
            let l2 = KCurve::from(create_line_segment(pts[2], pts[3]).unwrap());
            let l3 = KCurve::from(create_line_segment(pts[3], pts[0]).unwrap());
            let refs = [Some(&l0), Some(&l1), Some(&l2), Some(&l3)];
            create_linear_sweep(k, &refs, Vec3::new(0.0, -1.0, 0.0), 20.0, true)
        });
        let b = boolean(p, w, BooleanOp::Union).unwrap().unwrap();
        let before = b.volume(1e-9).unwrap();
        let e = edge_at(&b, [1.5, 0.0, 0.0]);
        blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, opts).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "leaning rib: {report}");
        let added = b.volume(1e-9).unwrap() - before;
        assert!((added - 2.8908665963295546).abs() < 1e-6, "added={added}");
    }
    // Curved top face (bulging arc top over normalized `[0, 1]` sweep wall UVs, both edges).
    {
        let (h, sag, r) = (1.0_f64, 0.2_f64, 1.25_f64);
        let rc = (1.0 + sag * sag) / (2.0 * sag);
        let zc = h + sag - rc;
        let p = make_box([-10.0, -10.0, -2.0], [20.0, 20.0, 2.0]).unwrap();
        let w = common::built(|k| {
            use solidcore::curve::curve::Curve as KCurve;
            use solidcore::math::{Point3, Vec3};
            use solidcore::nurbs::b_spline_curve::p1::{BSplineCurve, NurbCircleParam};
            use solidcore::primitive::api_curves::create_line_segment;
            use solidcore::sweep::api_brep::create_linear_sweep;
            let l0 = KCurve::from(
                create_line_segment(Point3::new(-1.0, 10.0, 0.0), Point3::new(1.0, 10.0, 0.0))
                    .unwrap(),
            );
            let l1 = KCurve::from(
                create_line_segment(Point3::new(1.0, 10.0, 0.0), Point3::new(1.0, 10.0, h))
                    .unwrap(),
            );
            let a = KCurve::from(
                BSplineCurve::create_arc_from_points(
                    Point3::new(0.0, 10.0, zc),
                    Point3::new(1.0, 10.0, h),
                    Point3::new(-1.0, 10.0, h),
                    NurbCircleParam::Quadratic,
                )
                .unwrap(),
            );
            let l2 = KCurve::from(
                create_line_segment(Point3::new(-1.0, 10.0, h), Point3::new(-1.0, 10.0, 0.0))
                    .unwrap(),
            );
            let refs = [Some(&l0), Some(&l1), Some(&a), Some(&l2)];
            create_linear_sweep(k, &refs, Vec3::new(0.0, -1.0, 0.0), 20.0, true)
        });
        let b = boolean(p, w, BooleanOp::Union).unwrap().unwrap();
        let before = b.volume(1e-9).unwrap();
        let e0 = edge_at(&b, [1.0, 0.0, 0.0]);
        let e1 = edge_at(&b, [-1.0, 0.0, 0.0]);
        blend_with(
            &b,
            Blend::Round,
            &[e0, e1],
            &[r],
            &[],
            Corners::Filled,
            opts,
        )
        .unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "curved top face: {report}");
        let added = b.volume(1e-9).unwrap() - before;
        let want = 40.0 * edge_contact_section(r, h);
        assert!((added - want).abs() < 1e-7, "added={added}, want={want}");
    }
    // Curved cylindrical ends (annular ring `rho in [13, 14]`, tab of height 1, `r = 1.02`).
    {
        let (c4, s4) = (0.4_f64.cos(), 0.4_f64.sin());
        let outer = make_cylinder([0.0, 0.0, -2.0], 14.0, 2.0).unwrap();
        let inner = make_cylinder([0.0, 0.0, -2.0], 13.0, 2.0).unwrap();
        let ring = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
        let wedge = common::built(|k| {
            use solidcore::curve::curve::Curve as KCurve;
            use solidcore::math::{Point3, Vec3};
            use solidcore::nurbs::b_spline_curve::p1::{BSplineCurve, NurbCircleParam};
            use solidcore::primitive::api_curves::create_line_segment;
            use solidcore::sweep::api_brep::create_linear_sweep;
            let l1 = KCurve::from(
                create_line_segment(
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(15.0 * c4, -15.0 * s4, 0.0),
                )
                .unwrap(),
            );
            let a1 = KCurve::from(
                BSplineCurve::create_arc_from_points(
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(15.0 * c4, -15.0 * s4, 0.0),
                    Point3::new(15.0 * c4, 15.0 * s4, 0.0),
                    NurbCircleParam::Quadratic,
                )
                .unwrap(),
            );
            let l2 = KCurve::from(
                create_line_segment(
                    Point3::new(15.0 * c4, 15.0 * s4, 0.0),
                    Point3::new(0.0, 0.0, 0.0),
                )
                .unwrap(),
            );
            let refs = [Some(&l1), Some(&a1), Some(&l2)];
            create_linear_sweep(k, &refs, Vec3::Z, 1.0, true)
        });
        let t_outer = make_cylinder([0.0, 0.0, 0.0], 14.0, 1.0).unwrap();
        let t_inner = make_cylinder([0.0, 0.0, 0.0], 13.0, 1.0).unwrap();
        let t_ring = boolean(t_outer, t_inner, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let tab = boolean(wedge, t_ring, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let body = boolean(ring, tab, BooleanOp::Union).unwrap().unwrap();
        let before = body.volume(1e-9).unwrap();
        let e = edge_at(&body, [13.5 * c4, 13.5 * s4, 0.0]);
        blend_with(
            &body,
            Blend::Round,
            &[e],
            &[1.02],
            &[],
            Corners::Filled,
            opts,
        )
        .unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "curved ends: {report}");
        let added = body.volume(1e-9).unwrap() - before;
        let approx = edge_contact_section(1.02, 1.0);
        assert!(
            (added - approx).abs() < 1e-3,
            "curved ends added={added}, approx={approx}"
        );
    }
    // L-wall 8 high: the round rolls onto the wall's edge from the first hair past it (8.0001: its
    // contact 0.0007° off the wall's normal, refused before tangency-labs/solidcraft#41435), as
    // well past it (8.1). On the L's 1120 it adds the section between its circle, the floor and the
    // edge, 20 long.
    for r in [8.0001, 8.1] {
        let a = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 2.0]).unwrap();
        let b = make_box([0.0, 0.0, 0.0], [2.0, 20.0, 10.0]).unwrap();
        let lw = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&lw, [2.0, 10.0, 2.0]);
        blend_with(&lw, Blend::Round, &[e], &[r], &[], Corners::Filled, opts).unwrap();
        let report = lw.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "l_wall {r}: {report}");
        let (vol, want) = (
            lw.volume(1e-9).unwrap(),
            1120.0 + 20.0 * edge_contact_section(r, 8.0),
        );
        assert!(
            (vol - want).abs() < 1e-6,
            "l_wall {r}: got {vol}, want {want}"
        );
    }
    // Shallow circular boss (`radius 4`, `height 0.3`) with round `0.6`: `onto_edge_only` is
    // false on the curved edge, so `sides_wholly_off` must not extend its trace onto the sharp
    // top rim and fail at the seam corner; it refuses with `RailLeavesFace` just below `0.3`.
    {
        let plate = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 2.0]).unwrap();
        let boss = make_cylinder([0.0, 0.0, 2.0], 4.0, 0.3).unwrap();
        let b = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&b, [4.0, 0.0, 2.0]);
        let err = blend_with(
            &b,
            Blend::Round,
            &[e],
            &[0.6],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap_err();
        match err {
            Error::TooLarge {
                size,
                why: Some(RoomReason::RailLeavesFace),
                ..
            } => assert!((0.28..=0.3).contains(&size), "size={size}"),
            other => panic!("expected RailLeavesFace TooLarge around 0.29, got {other:?}"),
        }
    }
}

/// A leaning wall and a floor, both 2 mm across, swept along y. Neither sharp rim alone
/// carries a large round while its other contact stays on the original face (#42565).
/// The two rims together do: E = (2, 0), W = (-1.2, 1.6) in x,z. Their chord has squared
/// length 12.8, midpoint (0.4, 0.8), and air-side unit normal (1, 2)/sqrt(5). Hence the
/// centre of a radius-r circle through both is (0.4, 0.8) + sqrt((r² - 3.2)/5) (1, 2).
/// The original section is 17*5 + 15*1.6 - 1.2*1.6/2 = 108.04. The added section is
/// triangle OEW (1.6) less the circular segment r²(theta - sin(theta))/2.
#[test]
fn a_round_past_both_faces_tries_the_two_sharp_rims_together() {
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    fixes();
    for sign in [1.0, -1.0] {
        let plane = Plane {
            origin: Vec3::new(0.0, sign * 20.0, 0.0),
            x: Vec3::new(sign, 0.0, 0.0),
            y: Vec3::Z,
        };
        let points = [
            (-15.0, -5.0),
            (2.0, -5.0),
            (2.0, 0.0),
            (0.0, 0.0),
            (-1.2, 1.6),
            (-15.0, 1.6),
        ]
        .map(|(x, z)| Vec2::new(x, z));
        let region = Region2 {
            outer: Loop2::polygon(&points),
            holes: vec![],
        };
        for r in [7.95_f64, 8.0, 8.05, 9.0, 12.0] {
            let b =
                extrude_planar_regions(&plane, std::slice::from_ref(&region), 0.0, 40.0).unwrap();
            let e = edge_at(&b, [0.0, sign * 17.0, 0.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
            let theta = 2.0 * (12.8_f64.sqrt() / (2.0 * r)).asin();
            let want = 40.0 * (108.04 + 1.6 - r * r * (theta - theta.sin()) / 2.0);
            let got = b.volume(1e-9).unwrap();
            assert!(
                (got - want).abs() < 1e-5,
                "sign {sign}, R{r}: {got}, want {want}"
            );
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "sign {sign}, R{r}: {report}");
            assert_eq!(b.solid_count().unwrap(), 1);
            // Both original rims remain at E and W, rather than a ledge above E.
            edge_at(&b, [sign * 2.0, 0.0, 0.0]);
            edge_at(&b, [-sign * 1.2, 0.0, 1.6]);
        }
        // Each face takes a round of up to 2*2 = 4 by itself. The pair leaves each face at
        // asin(1/sqrt(5)) - asin(sqrt(3.2)/r): 5.6 degrees at R5, inside the 10 degree tangency
        // margin of a ball on two edges, so R5 is still refused, naming that limit.
        let b = extrude_planar_regions(&plane, std::slice::from_ref(&region), 0.0, 40.0).unwrap();
        let e = edge_at(&b, [0.0, sign * 17.0, 0.0]);
        match blend(&b, Blend::Round, &[e], &[5.0], &[], Corners::Filled).unwrap_err() {
            Error::TooLarge {
                size,
                why: Some(RoomReason::RailLeavesFace),
                ..
            } => assert!((3.9..=4.0).contains(&size), "size={size}"),
            other => panic!("expected RailLeavesFace TooLarge just below 4, got {other:?}"),
        }
    }
}

/// An L-bracket whose inside faces are both 35 mm long (`40x20x5` joined with `5x20x40`) refuses
/// a 36 mm concave round with `RailLeavesFace` just below 35 mm (matching
/// `every-l-bracket-inside-bend-r36-refused`): rolling onto both sharp far edges at once lies
/// within the tangency tolerance (1.57 deg < 10 deg), so neither side rolls.
#[test]
fn l_bracket_past_both_faces_refuses_round() {
    fixes();
    let foot = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 5.0]).unwrap();
    let wall = make_box([0.0, 0.0, 0.0], [5.0, 20.0, 40.0]).unwrap();
    let bracket = boolean(foot, wall, BooleanOp::Union).unwrap().unwrap();
    let e = edge_at(&bracket, [5.0, 10.0, 5.0]);
    let err = blend_with(
        &bracket,
        Blend::Round,
        &[e],
        &[36.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap_err();
    match err {
        Error::TooLarge {
            size,
            why: Some(RoomReason::RailLeavesFace),
            ..
        } => assert!((34.8..=35.0).contains(&size), "size={size}"),
        other => panic!("expected RailLeavesFace TooLarge around 34.9, got {other:?}"),
    }
}

/// The six main-path regressions reported on #25613, grouped for a single
/// targeted diagnosis run; each retains its independent geometric assertions.
#[test]
fn reported_tangent_rollover_cases_still_build() {
    slot_roots_beside_a_hole_s_seam_round_in_one_fillet();
    a_lone_round_between_a_plane_and_a_cylinder_rolls_over_the_seam();
    a_round_rolled_onto_a_taller_boss_ends_inside_the_boss_face();
    a_lone_round_between_two_cylinders_rolls_over_the_seam_of_one();
    slot_roots_beside_a_hole_s_seam_have_their_bands_checked();
    slot_roots_on_both_sides_of_a_hole_s_seam_build_apart_or_are_refused_overlapping();
}

/// Closed-form volume of a stepped cylinder (radius `r_small`, height `h_small` on `z >= 0`
/// atop radius `r_big`, height `h_big` on `z <= 0`) with a concave round `r1` at `(r_small, 0)`
/// followed by a convex round `r2` at `(r_big, 0)`. When `r2 > r_big - (r_small + r1)`, the
/// convex round consumes the planar shoulder and rolls smoothly onto the concave torus.
fn stepped_shaft_volume(
    r_small: f64,
    h_small: f64,
    r_big: f64,
    h_big: f64,
    r1: f64,
    r2: f64,
) -> f64 {
    let int_arc = |rc: f64, zc: f64, rad: f64, sgn: f64, z0: f64, z1: f64| -> f64 {
        let eval = |u: f64| {
            let s = (rad * rad - u * u).max(0.0).sqrt();
            (rc * rc + rad * rad) * u - u * u * u / 3.0
                + sgn * rc * (u * s + rad * rad * (u / rad).clamp(-1.0, 1.0).asin())
        };
        eval(z1 - zc) - eval(z0 - zc)
    };
    let rc1 = r_small + r1;
    let zc1 = r1;
    let rc2 = r_big - r2;
    let dr = rc2 - rc1;
    if dr >= 0.0 {
        let v0 = PI * r_small * r_small * h_small + PI * r_big * r_big * h_big;
        let v_f1 = PI * (int_arc(rc1, zc1, r1, -1.0, 0.0, r1) - r_small * r_small * r1);
        let v_f2 = PI * (r_big * r_big * r2 - int_arc(rc2, -r2, r2, 1.0, -r2, 0.0));
        v0 + v_f1 - v_f2
    } else {
        let dz = -((r1 + r2) * (r1 + r2) - dr * dr).sqrt();
        let zc2 = zc1 + dz;
        let zt = zc1 + (r1 / (r1 + r2)) * dz;
        PI * (r_big * r_big * (zc2 + h_big)
            + int_arc(rc2, zc2, r2, 1.0, zc2, zt)
            + int_arc(rc1, zc1, r1, -1.0, zt, r1)
            + r_small * r_small * (h_small - r1))
    }
}

/// #26081: a convex round on a closed circular shoulder edge whose radius exceeds the narrow
/// planar annulus left by an inner concave round rolls cleanly onto the concave torus, matching
/// the exact Pappus volume even when the rollover is 0.00025 mm past the tangent seam (where the
/// torus seam aligns with the cylinder seam and the rail sits 9.8 nm off the annulus's plane).
#[test]
fn closed_circular_shoulder_round_rolls_over_narrow_annulus_onto_torus() {
    fixes();
    let (r_small, h_small, r_big, h_big, r1) = (2.095, 10.0, 4.49475, 6.0, 1.8);
    // Shoulder width is 4.49475 - (2.095 + 1.8) = 0.59975 mm.
    for r2 in [0.59, 0.6, 0.61, 0.7, 1.0] {
        let small = make_cylinder([0.0, 0.0, 0.0], r_small, h_small).unwrap();
        let big = make_cylinder([0.0, 0.0, -h_big], r_big, h_big).unwrap();
        let b = boolean(small, big, BooleanOp::Union).unwrap().unwrap();
        let e1 = edge_at(&b, [0.0, r_small, 0.0]);
        blend(&b, Blend::Round, &[e1], &[r1], &[], Corners::Filled).unwrap();
        let e2 = edge_at(&b, [0.0, r_big, 0.0]);
        blend(&b, Blend::Round, &[e2], &[r2], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r2={r2}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r2={r2}: {report}");
        let got = b.volume(1e-9).unwrap();
        let want = stepped_shaft_volume(r_small, h_small, r_big, h_big, r1, r2);
        assert!(
            (got - want).abs() < 1e-8,
            "r2={r2}: volume {got}, expected {want} (diff {})",
            (got - want).abs()
        );
    }
}

// A rim round where a pocket's walls stand on the outer rounds' tangent lines.
//
// The slab is 100 x 100 x 20 with every edge rounded 10, so its sides are half cylinders and
// its top is flat only for |x|, |y| <= 40. The pocket 80 x 80 through it puts its walls on
// those tangent lines. Its upright corners are rounded 22, and each round's cap at z = 20 is a
// flat face between the round and the two outer rounds' tangent lines: at the corner round's
// end it comes to a point, the line y = 40 (or x = -40) leaving the vertex along the rim. The
// rim round of radius 2 along the wall's top touches the outer round, not the cap, from its
// straight edge on into the corner, and rolls onto the cap partway along the corner's arc, at
// the angle acos(22 / 24) from the arc's end, where its ball's contact crosses that line. Its
// Join at the arc's end is on one ball for both rounds. It was refused ("no corner where its
// rounds meet could be built at this size", the Join's rail missing the smooth edge it looked
// for its end on).
//
// The removed volume is the round's: the material the ball, rolling on the wall and the top,
// cannot reach, the solid less its opening by the ball. A point of the solid is removed when
// its distance to E, the ball centres whose ball stays in the solid, exceeds the radius. Near a
// corner E is the centres at least 24 from the corner round's axis and at least 2 below the top,
// the flat cap or an outer round. The straight rim's section is in closed form, and so is the
// corner's where the ball touches the cap (its section is the square's spandrel 4 - pi there);
// where it touches the outer round, the corner's section is integrated by quadrature of that
// definition. A tip of the open pocket, where the wall stands on the centre of the slab
// corner's sphere, removes the straight section turned half a turn about the sphere's centre.

const SLAB: f64 = 50.0;
const THICK: f64 = 20.0;
const OUTER: f64 = 10.0;
const POCKET: f64 = 40.0;
const CORNER: f64 = 22.0;
const RIM: f64 = 2.0;

/// The slab with its edges rounded, less the pocket, its upright corners rounded. `open`: the
/// side at +x is cut away too (the pocket runs out there, a U), and only the corners at -x are
/// rounded.
fn rounded_pocket(open: bool) -> Body {
    let slab = make_box([-SLAB, -SLAB, 0.0], [2.0 * SLAB, 2.0 * SLAB, THICK]).unwrap();
    let mut outer = Vec::new();
    for z in [0.0, THICK] {
        for q in [[0.0, -SLAB], [0.0, SLAB], [-SLAB, 0.0], [SLAB, 0.0]] {
            outer.push(edge_at(&slab, [q[0], q[1], z]));
        }
    }
    for q in [[SLAB, SLAB], [-SLAB, SLAB], [SLAB, -SLAB], [-SLAB, -SLAB]] {
        outer.push(edge_at(&slab, [q[0], q[1], THICK / 2.0]));
    }
    blend(
        &slab,
        Blend::Round,
        &outer,
        &[OUTER; 12],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let cut = make_box(
        [-POCKET, -POCKET, -1.0],
        [2.0 * POCKET, 2.0 * POCKET, THICK + 2.0],
    )
    .unwrap();
    let mut b = boolean(slab, cut, BooleanOp::Subtract).unwrap().unwrap();
    let corners: &[[f64; 2]] = if open {
        let side = make_box([POCKET, -POCKET, -1.0], [SLAB, 2.0 * POCKET, THICK + 2.0]).unwrap();
        b = boolean(b, side, BooleanOp::Subtract).unwrap().unwrap();
        &[[-POCKET, POCKET], [-POCKET, -POCKET]]
    } else {
        &[
            [POCKET, POCKET],
            [-POCKET, POCKET],
            [POCKET, -POCKET],
            [-POCKET, -POCKET],
        ]
    };
    let edges: Vec<usize> = corners
        .iter()
        .map(|q| edge_at(&b, [q[0], q[1], THICK / 2.0]))
        .collect();
    let radii = vec![CORNER; edges.len()];
    blend(&b, Blend::Round, &edges, &radii, &[], Corners::Filled).unwrap();
    b
}

/// The rounded pocket's volume: the slab (its section a stadium: the flat 80 x 80 by 20, the
/// half cylinders along its sides, a sphere at its corners), less the pocket (and, open, the
/// half cylinder 80 long the side cut takes), with the corner rounds' fill.
fn pocket_volume(open: bool) -> f64 {
    let flat = 2.0 * (SLAB - OUTER);
    let slab = THICK * flat * flat
        + PI * OUTER * OUTER / 2.0 * 4.0 * flat
        + 4.0 / 3.0 * PI * det::powi(OUTER, 3);
    let side = if open {
        2.0 * POCKET * PI * OUTER * OUTER / 2.0
    } else {
        0.0
    };
    let corners = if open { 2.0 } else { 4.0 };
    slab - THICK * det::powi(2.0 * POCKET, 2) - side
        + corners * THICK * CORNER * CORNER * (1.0 - PI / 4.0)
}

/// The straight rim's removed section: in a plane x = const, between the wall y = 40 (the
/// material at y >= 40), the outer round (centre (40, 10), radius 10) and the ball (centre
/// (42, 10 + sqrt 60), radius 2, touching the round at y = 42.5): with u = y - 40,
/// the integral over [0, 2.5] of 10 + sqrt(100 - u^2) - (10 + sqrt 60) - sqrt(4 - (u - 2)^2).
fn straight_area() -> f64 {
    let a = det::asin(0.25);
    25.0 + (2.5 * 93.75_f64.sqrt() + 100.0 * a) / 2.0
        - 2.5 * (10.0 + 60.0_f64.sqrt())
        - ((0.5 * 3.75_f64.sqrt() + 4.0 * a) / 2.0 + PI)
}

/// The straight section's first moment about the line through the outer round's centre along
/// the rim (the tip's axis): the integral over [0, 2.5] of (circle^2 - ball^2) / 2,
/// 20 - 2u - sqrt 60 sqrt(4 - (u - 2)^2).
fn straight_moment() -> f64 {
    let a = det::asin(0.25);
    50.0 - 6.25 - 60.0_f64.sqrt() * ((0.5 * 3.75_f64.sqrt() + 4.0 * a) / 2.0 + PI)
}

/// The corner's axis, for the corner at (-40, 40).
const AX: [f64; 2] = [-(POCKET - CORNER), POCKET - CORNER];
/// The ball centres' distance from the corner's axis.
const RS: f64 = CORNER + RIM;

/// The point at radius `r`, angle `th` about the corner's axis (0 toward +y, the straight rim's
/// end; pi/2 toward -x).
fn polar(r: f64, th: f64) -> [f64; 2] {
    [AX[0] - r * det::sin(th), AX[1] + r * det::cos(th)]
}

/// The top at (x, y) by the corner: the flat cap for x >= -40, y <= 40, else an outer round.
fn top_z(x: f64, y: f64) -> f64 {
    let z0 = THICK - OUTER;
    if y > POCKET {
        z0 + (OUTER * OUTER - det::powi(y - POCKET, 2)).max(0.0).sqrt()
    } else if x < -POCKET {
        z0 + (OUTER * OUTER - det::powi(x + POCKET, 2)).max(0.0).sqrt()
    } else {
        THICK
    }
}

/// The ball centres' surface below the top, at (x, y).
fn centre_z(x: f64, y: f64) -> f64 {
    let (z0, d) = (THICK - OUTER, OUTER - RIM);
    if y > POCKET {
        z0 + (d * d - det::powi(y - POCKET, 2)).max(0.0).sqrt()
    } else if x < -POCKET {
        z0 + (d * d - det::powi(x + POCKET, 2)).max(0.0).sqrt()
    } else {
        THICK - RIM
    }
}

/// The spine, E's edge: the straight rim's for `t < 0` (along +x), the corner's for `t` in
/// [0, pi/2] (the angle about its axis).
fn spine(t: f64) -> [f64; 3] {
    if t < 0.0 {
        let zc = THICK - OUTER + ((OUTER - RIM) * (OUTER - RIM) - RIM * RIM).sqrt();
        return [AX[0] - t * RS, POCKET + RIM, zc];
    }
    let [x, y] = polar(RS, t);
    [x, y, centre_z(x, y)]
}

/// The distance from `p` to the spine near angle `th`: a scan, then golden sections.
fn spine_distance(p: [f64; 3], th: f64) -> f64 {
    let d2 = |t: f64| {
        let q = spine(t);
        det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2) + det::powi(p[2] - q[2], 2)
    };
    let (span, n) = (0.4, 40);
    let h = 2.0 * span / f64::from(n);
    let mut best = (f64::INFINITY, th);
    for i in 0..=n {
        let t = th - span + h * f64::from(i);
        let d = d2(t);
        if d < best.0 {
            best = (d, t);
        }
    }
    let g = (5.0_f64.sqrt() - 1.0) / 2.0;
    let (mut a, mut b) = (best.1 - h, best.1 + h);
    let (mut c, mut d) = (b - g * (b - a), a + g * (b - a));
    let (mut fc, mut fd) = (d2(c), d2(d));
    for _ in 0..80 {
        if fc < fd {
            (b, d, fd) = (d, c, fc);
            c = b - g * (b - a);
            fc = d2(c);
        } else {
            (a, c, fc) = (c, d, fd);
            d = a + g * (b - a);
            fd = d2(d);
        }
    }
    fc.min(fd).sqrt()
}

/// The distance from the point at radius `r`, angle `th` and height `z` to E: to its edge, the
/// spine; to its face r = 24 level with the point (where that is below the top's offset); or to
/// the top's offset, over r >= 24.
fn distance_to_centres(r: f64, th: f64, z: f64) -> f64 {
    let [x, y] = polar(r, th);
    let mut d = spine_distance([x, y, z], th);
    if r < RS {
        let [qx, qy] = polar(RS, th);
        if z <= centre_z(qx, qy) {
            d = d.min(RS - r);
        }
    } else if y > POCKET {
        let (u, w) = (y - POCKET, z - (THICK - OUTER));
        let n = det::hypot(u, w);
        let qy = POCKET + (OUTER - RIM) * u / n;
        if qy > POCKET && det::hypot(x - AX[0], qy - AX[1]) >= RS {
            d = d.min((n - (OUTER - RIM)).abs());
        }
    } else {
        d = d.min((z - (THICK - RIM)).abs());
    }
    d
}

/// The margin a top point's distance to E must exceed the ball's radius by to be removed. Past
/// the ball's contact the top stands exactly the radius off E (the top's offset is E's face), so
/// rounding alone would decide it; inside the contact the distance grows as the square of the
/// way in, so the margin moves the contact by less than 1e-4 and the volume by less than 1e-10.
const TOP_MARGIN: f64 = 1e-9;

/// How much of the line at radius `r`, angle `th` the round removes: from the top down to where
/// the distance to E comes down to the ball's radius.
fn removed_length(r: f64, th: f64) -> f64 {
    let [x, y] = polar(r, th);
    let t = top_z(x, y);
    if distance_to_centres(r, th, t) <= RIM + TOP_MARGIN {
        return 0.0;
    }
    let (mut lo, mut hi) = (t - 3.0 * RIM, t);
    for _ in 0..60 {
        let m = 0.5 * (lo + hi);
        if distance_to_centres(r, th, m) > RIM {
            hi = m;
        } else {
            lo = m;
        }
    }
    t - hi
}

/// Composite Gauss-Legendre, eight points on each of `n` panels.
fn gauss(f: impl Fn(f64) -> f64, a: f64, b: f64, n: u32) -> f64 {
    const X: [f64; 4] = [
        0.183_434_642_495_649_8,
        0.525_532_409_916_329,
        0.796_666_477_413_626_7,
        0.960_289_856_497_536_3,
    ];
    const W: [f64; 4] = [
        0.362_683_783_378_362,
        0.313_706_645_877_887_3,
        0.222_381_034_453_374_5,
        0.101_228_536_290_376_3,
    ];
    let h = (b - a) / f64::from(n);
    let mut s = 0.0;
    for i in 0..n {
        let m = a + (f64::from(i) + 0.5) * h;
        for (x, w) in X.iter().zip(W) {
            s += w * (f(m + 0.5 * h * x) + f(m - 0.5 * h * x));
        }
    }
    s * 0.5 * h
}

/// The corner's section moment about its axis at angle `th`: the integral over r of r times
/// the removed length, r = 22 + u^2 near the wall (where the ball's section leaves it as a
/// square root), split where the top's seam y = 40 crosses and ended where the ball touches
/// the top (the top's point stops being removed).
fn corner_section_moment(th: f64, n: u32) -> f64 {
    let top_removed = |r: f64| {
        let [x, y] = polar(r, th);
        distance_to_centres(r, th, top_z(x, y)) > RIM + TOP_MARGIN
    };
    let (mut lo, mut hi) = (CORNER, RS + RIM);
    for _ in 0..60 {
        let m = 0.5 * (lo + hi);
        if top_removed(m) {
            lo = m;
        } else {
            hi = m;
        }
    }
    let rm = lo;
    let f = |r: f64| removed_length(r, th) * r;
    let g = |u: f64| f(CORNER + u * u) * 2.0 * u;
    let rk = (POCKET - AX[1]) / det::cos(th);
    if CORNER < rk && rk < rm {
        gauss(g, 0.0, (rk - CORNER).sqrt(), n) + gauss(f, rk, rm, n)
    } else {
        gauss(g, 0.0, (rm - CORNER).sqrt(), n)
    }
}

/// The angle from the arc's end at which the ball leaves the outer round for the cap.
fn leaves_round() -> f64 {
    det::acos((POCKET - AX[1]) / RS)
}

/// The flat cap's section moment, in closed form: the spandrel r in [22, 24], z from
/// 18 + sqrt(4 - (r - 24)^2) to 20, its integral of r: 92 - 24 pi + 8/3.
fn spandrel_moment() -> f64 {
    let (a, b) = (CORNER, RS);
    RIM * (b * b - a * a) / 2.0 - (RS * PI * RIM * RIM / 4.0 - det::powi(RIM, 3) / 3.0)
}

/// One corner's removed volume: twice its half up to the diagonal, the ball on the outer round
/// up to [`leaves_round`], on the cap past it.
fn corner_volume() -> f64 {
    let ts = leaves_round();
    let rolled = gauss(|th| corner_section_moment(th, 2), 0.0, ts, 3);
    2.0 * (rolled + (PI / 4.0 - ts) * spandrel_moment())
}

#[test]
fn the_rim_oracle_meets_its_closed_forms() {
    // the straight section's area and moment against the quadrature of their integrands
    let area = gauss(
        |w| {
            let u = w * w;
            ((OUTER * OUTER - u * u).sqrt()
                - 60.0_f64.sqrt()
                - (4.0 - det::powi(u - 2.0, 2)).max(0.0).sqrt())
                * 2.0
                * w
        },
        0.0,
        2.5_f64.sqrt(),
        200,
    );
    assert!(
        (area - straight_area()).abs() < 1e-12,
        "{area} {}",
        straight_area()
    );
    // at the arc's end the corner's section is the straight one: its moment about the
    // corner's axis, 22 + u from it
    let moment = gauss(
        |w| {
            let u = w * w;
            let len = (OUTER * OUTER - u * u).sqrt()
                - 60.0_f64.sqrt()
                - (4.0 - det::powi(u - 2.0, 2)).max(0.0).sqrt();
            len * (CORNER + u) * 2.0 * w
        },
        0.0,
        2.5_f64.sqrt(),
        200,
    );
    let at_end = corner_section_moment(0.0, 2);
    assert!((at_end - moment).abs() < 1e-8, "{at_end} {moment}");
    // past the angle where the ball leaves the round, the spandrel's
    for th in [leaves_round(), 0.6, PI / 4.0] {
        let m = corner_section_moment(th, 2);
        assert!(
            (m - spandrel_moment()).abs() < 1e-8,
            "{th}: {m} {}",
            spandrel_moment()
        );
    }
    // the moment of the tip's section: its quadrature
    let tip = gauss(
        |w| {
            let u = w * w;
            (20.0 - 2.0 * u - 60.0_f64.sqrt() * (4.0 - det::powi(u - 2.0, 2)).max(0.0).sqrt())
                * 2.0
                * w
        },
        0.0,
        2.5_f64.sqrt(),
        200,
    );
    assert!(
        (tip - straight_moment()).abs() < 1e-12,
        "{tip} {}",
        straight_moment()
    );
}

/// The rim's edges in the order its tangent chain runs (as SolidCraft hands a chain over): round
/// the top, and, open, on round its tip at -y, back along the bottom and round the tip at +y.
/// Which round comes first at each Join follows the order, and both orders are run.
fn rim_edges(b: &Body, open: bool) -> Vec<usize> {
    let m = POCKET - CORNER + CORNER * std::f64::consts::FRAC_1_SQRT_2;
    let s = OUTER * std::f64::consts::FRAC_1_SQRT_2;
    let (top, bottom, mid) = (THICK, 0.0, THICK / 2.0);
    let points: Vec<[f64; 3]> = if open {
        // the straights along y run from the corner round's end at x = -18 to the tip at 40
        let x = (POCKET - (POCKET - CORNER)) / 2.0;
        vec![
            [x, POCKET, top],
            [-m, m, top],
            [-POCKET, 0.0, top],
            [-m, -m, top],
            [x, -POCKET, top],
            [POCKET + s, -POCKET, mid + s],
            [POCKET + s, -POCKET, mid - s],
            [x, -POCKET, bottom],
            [-m, -m, bottom],
            [-POCKET, 0.0, bottom],
            [-m, m, bottom],
            [x, POCKET, bottom],
            [POCKET + s, POCKET, mid - s],
            [POCKET + s, POCKET, mid + s],
        ]
    } else {
        vec![
            [0.0, POCKET, top],
            [m, m, top],
            [POCKET, 0.0, top],
            [m, -m, top],
            [0.0, -POCKET, top],
            [-m, -m, top],
            [-POCKET, 0.0, top],
            [-m, m, top],
        ]
    };
    points.iter().map(|&p| edge_at(b, p)).collect()
}

/// How far the rounds' fitted pieces may make the removed volume differ from the oracle's.
///
/// The round is exact (a cylinder, a torus, a procedural round by its definition) except where
/// its ball rolls on an outer round: from each end of a corner's arc to [`leaves_round`], two
/// pieces an arc, `pieces` in all, which are fitted. A fitted piece lies within its solver's
/// approximation tolerance `fit` of the round, and the volume between them is at most the
/// piece's area times `fit`. A piece's area is at most its section's arc times its spine's
/// length times the ratio of the round's farthest point from the corner's axis to its spine's
/// (26 / 24): the section turns from the wall's normal to the outer round's, a quarter turn and
/// at most asin(2.5 / 10) more (the contact 2.5 past the tangent line at the arc's end), on the
/// ball of radius 2; the spine runs `24 leaves_round()` round the axis and climbs from
/// z = 10 + sqrt 60 to 18.
fn fitted_bound(pieces: f64, fit: f64) -> f64 {
    let turn = PI / 2.0 + det::asin(RIM * OUTER / (OUTER - RIM) / OUTER);
    let climb =
        (THICK - RIM) - (THICK - OUTER + ((OUTER - RIM) * (OUTER - RIM) - RIM * RIM).sqrt());
    let spine = RS * leaves_round() + climb;
    pieces * RIM * turn * spine * (RS + RIM) / RS * fit
}

/// The solver's approximation tolerance for the rim's edges of `b`: `SetFilletParameters` fits
/// a round to 4 times how accurately its edge is known (`TOL_FACTOR`), which is at most the
/// larger of the edge's stored tolerance and the body's.
fn rim_fit_tolerance(b: &Body, rim: &[usize]) -> f64 {
    let (record, _) = b.to_record().unwrap();
    let (_, brep) = common::kernel_copy(b);
    let stored = rim
        .iter()
        .map(|&e| record.edges[e].tolerance)
        .fold(brep.tolerance(), f64::max);
    4.0 * stored
}

/// The Joins where the rim's straight meets a corner's arc, at `z_wall` and `z_top` (the
/// ball's contacts on the wall and on the outer round): each a vertex on the wall's upright
/// seam and one on the outer round, the one ball both rounds share there
/// (`10 + sqrt 60`, `10 + sqrt 60 * 10 / 8` at the top; mirrored at the bottom).
fn join_points(open: bool) -> Vec<[f64; 3]> {
    let zw = THICK - OUTER + ((OUTER - RIM) * (OUTER - RIM) - RIM * RIM).sqrt();
    let zt = THICK - OUTER + 60.0_f64.sqrt() * OUTER / (OUTER - RIM);
    let out = POCKET + RIM * OUTER / (OUTER - RIM);
    let a = POCKET - CORNER;
    let levels: &[(f64, f64)] = if open {
        &[(zw, zt), (THICK - zw, THICK - zt)]
    } else {
        &[(zw, zt)]
    };
    let xs: &[f64] = if open { &[-1.0] } else { &[-1.0, 1.0] };
    let mut points = Vec::new();
    for &(w, t) in levels {
        for &sx in xs {
            for sy in [-1.0, 1.0] {
                points.push([sx * a, sy * POCKET, w]);
                points.push([sx * a, sy * out, t]);
                points.push([sx * POCKET, sy * a, w]);
                points.push([sx * out, sy * a, t]);
            }
        }
    }
    points
}

fn assert_rim_round(open: bool, removed: f64) {
    fixes();
    let v0 = pocket_volume(open);
    // two fitted pieces at each corner arc: four arcs either way
    let pieces = 8.0;
    for reversed in [false, true] {
        let b = rounded_pocket(open);
        let before = b.volume(1e-10).unwrap();
        assert!(
            (before - v0).abs() < 1e-6 * v0,
            "open {open}: {before} {v0}"
        );
        let mut rim = rim_edges(&b, open);
        if reversed {
            rim.reverse();
        }
        let fit = rim_fit_tolerance(&b, &rim);
        blend(
            &b,
            Blend::Round,
            &rim,
            &vec![RIM; rim.len()],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("open {open}, reversed {reversed}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "open {open}, reversed {reversed}: {report}"
        );
        // the volume the round takes, measured on this body, against the oracle's: the
        // fixture's own error cannot hide the round's
        let taken = before - b.volume(1e-10).unwrap();
        let bound = fitted_bound(pieces, fit);
        assert!(
            (taken - removed).abs() <= bound,
            "open {open}, reversed {reversed}: took {taken}, the round takes {removed} \
             (within {bound} for its fitted pieces)"
        );
        // each Join ends both rounds on their one ball: its vertices at the ball's contacts,
        // within the fit's tolerance (the ordinary end search's is no looser)
        let (record, _) = b.to_record().unwrap();
        for q in join_points(open) {
            let nearest = record
                .vertices
                .iter()
                .map(|v| {
                    let p = v.point;
                    (det::powi(p[0] - q[0], 2)
                        + det::powi(p[1] - q[1], 2)
                        + det::powi(p[2] - q[2], 2))
                    .sqrt()
                })
                .fold(f64::INFINITY, f64::min);
            assert!(
                nearest <= fit,
                "open {open}, reversed {reversed}: the Join's vertex {q:?} is {nearest} off \
                 (fit tolerance {fit})"
            );
        }
    }
}

#[test]
fn a_rim_round_on_the_outer_round_rolls_onto_the_corner_round_s_cap_partway() {
    let straight = 2.0 * (POCKET - CORNER);
    assert_rim_round(
        false,
        4.0 * straight * straight_area() + 4.0 * corner_volume(),
    );
}

#[test]
fn a_rim_round_round_a_pocket_that_runs_out_takes_its_tips() {
    // the walls along y from the corner round's end to the tip, and the wall at -x between
    // its corner rounds, top and bottom; the corners top and bottom; each tip half a turn
    let along = POCKET + (POCKET - CORNER);
    let across = 2.0 * (POCKET - CORNER);
    let removed = 2.0 * ((2.0 * along + across) * straight_area() + 2.0 * corner_volume())
        + 2.0 * PI * straight_moment();
    assert_rim_round(true, removed);
}

/// The wall's thickness, the depth at which the window's sides turn into the cuts across its
/// inner corners, and the window's ceiling in [`wall_with_window`].
const WALL: f64 = 3.0;
const CORNER_CUT_AT: f64 = 2.6;
const CEILING: f64 = 45.0;

/// SolidCraft #27668 reduced to planes: a wall 3 thick (x from 0 to 3, 60 along y, 60 tall) with
/// a window through it from z = 15 to z = 45. In plan the window's sides are the lines
/// `|y| = 15 + m x` from the outer face in to x = `cut_at`, and from there it narrows by 1.05 per
/// unit of x, so with `cut_at` under the wall's thickness the inner corners of the window stay
/// filled: the ceiling (z = 45, facing down) is bounded there by the top edge of a small wall
/// that hangs from it, across each inner corner. `cut_at` at the thickness or more is a window
/// with whole corners.
fn wall_with_window(m: f64, cut_at: f64) -> Body {
    wall_with_windows(m, &[cut_at])
}

/// [`wall_with_window`] with a window for each of `cuts_at`, the `i`-th's middle at y = 60 i,
/// in a wall 60 long a window (y from -30 to 60 n - 30).
fn wall_with_windows(m: f64, cuts_at: &[f64]) -> Body {
    let length = 60.0 * cuts_at.len() as f64;
    let mut wall = make_box([0.0, -30.0, 0.0], [WALL, length, 60.0]).unwrap();
    for (i, &cut_at) in cuts_at.iter().enumerate() {
        let window = window_cutter(m, cut_at, 60.0 * i as f64);
        wall = boolean(wall, window, BooleanOp::Subtract).unwrap().unwrap();
    }
    wall
}

/// [`wall_with_window`]'s wall with such a window centred at each y of `centres` (rising), the
/// wall reaching 30 past the first and the last.
fn wall_with_close_windows(m: f64, cut_at: f64, centres: &[f64]) -> Body {
    let (first, last) = (centres[0], centres[centres.len() - 1]);
    let mut wall = make_box([0.0, first - 30.0, 0.0], [WALL, last - first + 60.0, 60.0]).unwrap();
    for &y in centres {
        let window = window_cutter(m, cut_at, y);
        wall = boolean(wall, window, BooleanOp::Subtract).unwrap().unwrap();
    }
    wall
}

/// The prism [`wall_with_window`] cuts its window with, its middle at y = `middle`.
fn window_cutter(m: f64, cut_at: f64, middle: f64) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let side = |x: f64| 15.0 + m * x;
    let mut half = vec![[-1.0, side(-1.0)]];
    if cut_at < WALL {
        half.push([cut_at, side(cut_at)]);
        half.push([3.5, side(cut_at) - 1.05 * (3.5 - cut_at)]);
    } else {
        half.push([3.5, side(3.5)]);
    }
    let mut points: Vec<[f64; 3]> = half.iter().map(|p| [p[0], middle - p[1], 15.0]).collect();
    points.extend(half.iter().rev().map(|p| [p[0], middle + p[1], 15.0]));
    let outline: Vec<Curve> = (0..points.len())
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % points.len()],
        })
        .collect();
    extrude(
        &outline,
        [0.0, 0.0, 1.0],
        CEILING - 15.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// What an equal chamfer `d` of the window's outer top edge (x = 0, z = 45) takes from
/// [`wall_with_window`]: the wedge x + (z - 45) < d over the edge, between the planes of the
/// window's sides continued upwards, `|y| < 15 + m x`. Its section at x is `d - x` tall and
/// `2 (15 + m x)` long: the integral over x from 0 to d is `15 d^2 + m d^3 / 3`. All of it lies
/// in the wall above the ceiling while d is under the wall's thickness, whatever the window's
/// inner corners are.
fn window_chamfer_removed(m: f64, d: f64) -> f64 {
    15.0 * d * d + m * det::powi(d, 3) / 3.0
}

/// The chamfer `d` of the window's outer top edge builds, valid and closed, with the closed
/// form's volume and `faces` faces.
fn assert_window_chamfer_builds(m: f64, cut_at: f64, d: f64, faces: usize) {
    let what = format!("m {m} cut_at {cut_at} d {d}");
    let b = wall_with_window(m, cut_at);
    let before = b.volume(1e-10).unwrap();
    let shells = common::kernel_copy(&b).1.shells().len();
    let e = edge_at(&b, [0.0, 0.0, CEILING]);
    blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
        .unwrap_or_else(|err| panic!("{what}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    let after = b.volume(1e-10).unwrap();
    let expected = before - window_chamfer_removed(m, d);
    assert!(
        (after - expected).abs() < 1e-6,
        "{what}: volume {after}, expected {expected}"
    );
    let (_, brep) = common::kernel_copy(&b);
    assert_eq!(brep.shells().len(), shells, "{what}: shells");
    assert_eq!(brep.face_list().len(), faces, "{what}: faces");
}

/// The fixture's own volume, and the chamfers that stay on the ceiling (as on main): the
/// window with filled corners up to the depth of the corner cuts, the window with whole
/// corners up to the wall's thickness. A rail through the ceiling's corner to within the
/// tolerance still builds.
#[test]
fn a_window_chamfer_that_stays_on_the_ceiling_builds() {
    fixes();
    let b = wall_with_window(0.2, CORNER_CUT_AT);
    // the window in plan: 2 (15 + 0.2 x) over the thickness, less the two filled corners
    let area = 91.8 - 2.0 * 0.5 * 0.4 * (1.25 * 0.4);
    let volume = b.volume(1e-10).unwrap();
    assert!((volume - (10800.0 - 30.0 * area)).abs() < 1e-8, "{volume}");
    // 2.60001: the rail passes the corner cuts' ends by less than the solver's tolerance
    for d in [2.0, 2.59, 2.600_01] {
        assert_window_chamfer_builds(0.2, CORNER_CUT_AT, d, 13);
    }
    for d in [2.8, 2.95] {
        assert_window_chamfer_builds(0.2, WALL, d, 11);
    }
    // the whole thickness: the rail lies on the ceiling's far edge, and the ceiling is gone
    assert_window_chamfer_builds(0.2, WALL, WALL, 10);
}

/// #27668: past the depth of the corner cuts the chamfer's rail on the ceiling reaches the top
/// edge of the small wall across each inner corner before the window's side, past the end of
/// the chamfered edge. The chamfer is built as if the ceiling went on (docs/generic-blend.md
/// 3.4), taking exactly the closed form's wedge: the top of each filled corner is left as a
/// small flat shelf at the ceiling's height, facing up, two faces more than the 13 of a
/// chamfer that stays on the ceiling. It was refused with "Fillet Solver Error: Unable to
/// Process Rollover".
#[test]
fn a_window_chamfer_past_its_filled_corners_builds_as_if_the_ceiling_went_on() {
    fixes();
    for d in [2.61, 2.8, 2.95] {
        assert_window_chamfer_builds(0.2, CORNER_CUT_AT, d, 15);
    }
}

/// The refusal of a blend `size` of kind `kind` of the window's outer top edge: the size it
/// names, with its kind and reason, where it says that size builds.
fn window_blend_refusal(m: f64, cut_at: f64, kind: Blend, size: f64) -> (f64, FitKind, RoomReason) {
    let b = wall_with_window(m, cut_at);
    let e = edge_at(&b, [0.0, 0.0, CEILING]);
    match blend(&b, kind, &[e], &[size], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size: fit,
            kind: fit_kind,
            why: Some(why),
            builds: true,
            ..
        }) => (fit, fit_kind, why),
        other => panic!("m {m} cut_at {cut_at} {kind:?} {size}: {other:?}"),
    }
}

/// The half-width of [`wall_with_window`]'s window `x` in from the outer face, the planes of its
/// sides and of its corner cuts carried on: `15 + m x` up to `cut_at`, then less 1.05 per unit
/// of x past it.
fn window_half_width(m: f64, cut_at: f64, x: f64) -> f64 {
    let side = 15.0 + m * x.min(cut_at);
    if x <= cut_at {
        side
    } else {
        side - 1.05 * (x - cut_at)
    }
}

/// What a blend of the window's outer top edge (x = 0, z = 45) takes from [`wall_with_window`]
/// when it is cut off by the window's walls carried on up through the ceiling: the integral
/// over x of its section's height above the ceiling, `height(x)` (zero past `reach`), times
/// the window's width there, [`window_half_width`] twice. Simpson's rule over x = t^2, on each
/// side of `cut_at` (where the width bends): the height of a round has a square-root end at the
/// edge (x = 0), smooth in t, and the width is linear in x on each piece. 2000 panels a piece
/// leave an error far below the tests'.
fn window_blend_cut_off_removed(
    m: f64,
    cut_at: f64,
    reach: f64,
    height: impl Fn(f64) -> f64,
) -> f64 {
    let f = |t: f64| {
        let x = t * t;
        2.0 * t * height(x) * 2.0 * window_half_width(m, cut_at, x)
    };
    let simpson = |lo: f64, hi: f64| {
        let n = 2000;
        let h = (hi - lo) / f64::from(n);
        let mut sum = f(lo) + f(hi);
        for i in 1..n {
            let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
            sum += weight * f(lo + f64::from(i) * h);
        }
        sum * h / 3.0
    };
    if reach <= cut_at {
        simpson(0.0, reach.sqrt())
    } else {
        simpson(0.0, cut_at.sqrt()) + simpson(cut_at.sqrt(), reach.sqrt())
    }
}

/// What an equal chamfer `d` of the window's outer top edge takes when cut off by the window's
/// walls carried on: section height `d - x`. In closed form: the wedge over the window's
/// sides, [`window_chamfer_removed`], less what lies past the planes of the corner cuts where
/// `d` passes `cut_at`, the width there short by `2 (m + 1.05) (x - cut_at)`:
/// `(m + 1.05) (d - cut_at)^3 / 3`. (Checked against [`window_blend_cut_off_removed`].)
fn window_chamfer_cut_off_removed(m: f64, cut_at: f64, d: f64) -> f64 {
    let past = (d - cut_at).max(0.0);
    window_chamfer_removed(m, d) - (m + 1.05) * det::powi(past, 3) / 3.0
}

/// The blend `size` of kind `kind` of the window's outer top edge builds, valid and closed (as
/// many shells as before, one solid), taking `expected` to within `tolerance`.
fn assert_window_blend_cut_off(
    m: f64,
    cut_at: f64,
    kind: Blend,
    size: f64,
    expected: f64,
    tolerance: f64,
) {
    let what = format!("m {m} cut_at {cut_at} {kind:?} {size}");
    let b = wall_with_window(m, cut_at);
    let before = b.volume(1e-10).unwrap();
    let shells = common::kernel_copy(&b).1.shells().len();
    let e = edge_at(&b, [0.0, 0.0, CEILING]);
    // without the caller's last try for square walls, refused as before
    // (`BlendOptions::square_wall_runs`), the part untouched, and the refusal counted, which
    // tells the caller the last try has something to answer
    let counted = solidcore_ops::square_wall_refusals();
    let refused = blend(&b, kind, &[e], &[size], &[], Corners::Filled);
    assert!(
        matches!(
            refused,
            Err(Error::TooLarge {
                why: Some(RoomReason::RunsIntoMaterial),
                ..
            })
        ),
        "{what}: {refused:?}"
    );
    assert!(
        solidcore_ops::square_wall_refusals() > counted,
        "{what}: the refusal is not counted"
    );
    assert!(
        (b.volume(1e-10).unwrap() - before).abs() < 1e-9,
        "{what}: touched"
    );
    let last_try = BlendOptions {
        square_wall_runs: true,
        ..BlendOptions::default()
    };
    blend_with(&b, kind, &[e], &[size], &[], Corners::Filled, last_try)
        .unwrap_or_else(|err| panic!("{what}: {err:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    assert_eq!(b.solid_count().unwrap(), 1, "{what}: solids");
    assert_eq!(
        common::kernel_copy(&b).1.shells().len(),
        shells,
        "{what}: shells"
    );
    let removed = before - b.volume(1e-10).unwrap();
    assert!(
        (removed - expected).abs() < tolerance,
        "{what}: removed {removed}, expected {expected}"
    );
}

/// #27668: a hair past the depth of the corner cuts (within about a thousandth of a millimetre)
/// the shelf the chamfer would leave on each filled corner is smaller than the tolerance its
/// pieces are sewn to. It was refused as a leaking trim (2.6001, 2.6005) and as "Corner
/// Geometry Computation Failure" (2.601). Where the shelf still sews the chamfer builds as if
/// the ceiling went on (from 2.6005 on the window that widens, from 2.601 on the square one).
/// Below that it was refused, naming the size at which its rail reaches the corner cut less
/// the fit margin. It now builds cut off by the window's walls carried on up through the
/// ceiling, as a blend running into an open run of walls standing on its face does
/// (tangency-labs/solidcore#3466): valid and closed, taking
/// [`window_chamfer_cut_off_removed`]. Past the corner cuts by at most 0.0005, that differs from
/// the wedge as if the ceiling went on by under 1e-10, so both readings agree with it here.
#[test]
fn a_window_chamfer_a_hair_past_its_filled_corners_builds() {
    fixes();
    for (m, d) in [(0.2, 2.6001), (0.0, 2.6001), (0.0, 2.6005)] {
        let expected = window_chamfer_cut_off_removed(m, CORNER_CUT_AT, d);
        let integrated = window_blend_cut_off_removed(m, CORNER_CUT_AT, d, |x| d - x);
        assert!(
            (integrated - expected).abs() < 1e-9,
            "m {m} d {d}: closed form {expected}, integrated {integrated}"
        );
        assert_window_blend_cut_off(m, CORNER_CUT_AT, Blend::Chamfer, d, expected, 1e-6);
    }
    for (m, d) in [(0.2, 2.6005), (0.2, 2.601), (0.0, 2.601)] {
        assert_window_chamfer_builds(m, CORNER_CUT_AT, d, 15);
    }
}

/// #27668: a window with square sides (m = 0) and one that narrows with depth (m = -0.2), where
/// the rail leaves the ceiling between the ends of the chamfered edge: refused as "Corner
/// Geometry Computation Failure".
#[test]
fn a_window_chamfer_past_filled_corners_between_the_edge_s_ends_builds() {
    fixes();
    for m in [0.0, -0.2] {
        for d in [2.61, 2.8] {
            assert_window_chamfer_builds(m, CORNER_CUT_AT, d, 15);
        }
    }
}

/// #27668: a round of the same edge past the depth of the corner cuts is not built as if the
/// ceiling went on: its face would meet the ceiling's continuation, the shelf, tangentially,
/// leaving a crevice of no angle along the shelf. It was refused with "Fillet Solver Error: Unable to Process
/// Rollover" where its rail leaves the ceiling past the edge's end (m = 0.2), naming no size.
/// It was then refused as running into the material, naming a radius under the one at which
/// its rail reaches the corner cut. It now builds cut off by the window's walls carried on up
/// through the ceiling (the planes of its sides and of its corner cuts), as a blend running
/// into an open run of walls standing on its face does (tangency-labs/solidcore#3466), so no
/// crevice is left: valid and closed. What it takes, [`window_blend_cut_off_removed`]: the
/// round's section `x` in from the outer face rises `r - sqrt(r^2 - (r - x)^2)` above the
/// ceiling (the square of side r at the edge less the quarter disc of the ball, centred r in
/// from the face and r above the ceiling), out to the rail at x = r, over the window's width
/// there. Past the corner cuts the planes of the cuts take it in, by `2 (m + 1.05) (x - 2.6)`,
/// so this is not the wedge as if the ceiling went on: at r 2.95 the two differ by about 5e-4,
/// well over the tolerance of 1e-6.
#[test]
fn a_window_round_past_its_filled_corners_builds_cut_off_by_the_window_s_walls() {
    fixes();
    for m in [0.2, 0.0] {
        for r in [2.61, 2.8, 2.95] {
            let expected = window_blend_cut_off_removed(m, CORNER_CUT_AT, r, |x: f64| {
                r - (r * r - (r - x) * (r - x)).max(0.0).sqrt()
            });
            assert_window_blend_cut_off(m, CORNER_CUT_AT, Blend::Round, r, expected, 1e-6);
        }
    }
}

/// The edges at `mids` of `b` blended with the last try for square walls, in one feature or
/// one feature each; the volume taken, the result valid, one solid, its shells as before.
fn window_blends_removed(
    b: &Body,
    mids: &[[f64; 3]],
    kind: Blend,
    size: f64,
    together: bool,
    what: &str,
) -> Result<f64, Error> {
    let before = b.volume(1e-10).unwrap();
    let shells = common::kernel_copy(b).1.shells().len();
    let features: Vec<&[[f64; 3]]> = if together {
        vec![mids]
    } else {
        mids.chunks(1).collect()
    };
    for picks in features {
        let last_try = BlendOptions {
            square_wall_runs: true,
            ..BlendOptions::default()
        };
        let edges: Vec<usize> = picks.iter().map(|m| edge_at(b, *m)).collect();
        let sizes = vec![size; edges.len()];
        blend_with(b, kind, &edges, &sizes, &[], Corners::Filled, last_try)?;
    }
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    assert_eq!(b.solid_count().unwrap(), 1, "{what}: solids");
    assert_eq!(
        common::kernel_copy(b).1.shells().len(),
        shells,
        "{what}: shells"
    );
    Ok(before - b.volume(1e-10).unwrap())
}

/// The windows' top and bottom edges blended in ONE feature take what each edge takes alone,
/// [`window_blend_cut_off_removed`] each (the bottom edge is the top's mirror image), whatever
/// order they are picked in, and what a feature per edge takes: on one window, and on two with
/// 4 or 1 of wall between them. The blends lie clear of each other, so their volumes add. Built
/// together, the walls' material given back at one edge undid the blend of the other, and the
/// solid was wrong without a word (found in the review of solidcraft#34873).
#[test]
fn window_blends_of_several_edges_in_one_feature_take_what_each_takes_alone() {
    fixes();
    let r = 2.8;
    let round = |x: f64| r - (r * r - (r - x) * (r - x)).max(0.0).sqrt();
    // (a chamfer deeper than a hair past the corner cuts builds without the walls)
    let d = 2.6001;
    for (kind, size, each) in [
        (
            Blend::Round,
            r,
            window_blend_cut_off_removed(0.0, CORNER_CUT_AT, r, round),
        ),
        (
            Blend::Chamfer,
            d,
            window_chamfer_cut_off_removed(0.0, CORNER_CUT_AT, d),
        ),
    ] {
        // (31 from the first window's middle, the walls between two are 1 thick)
        for centres in [&[0.0][..], &[-17.0, 17.0], &[0.0, 31.0]] {
            // the chamfer a hair past the corner cuts on a second window is refused, as a
            // feature an edge is (the test below)
            if kind == Blend::Chamfer && centres.len() > 1 {
                continue;
            }
            let mut mids: Vec<[f64; 3]> = Vec::new();
            for &y in centres {
                mids.push([0.0, y, CEILING]);
                mids.push([0.0, y, 15.0]);
            }
            let expected = each * f64::from(u32::try_from(mids.len()).unwrap());
            let mut turned = mids.clone();
            turned.reverse();
            for (picks, together) in [(&mids, true), (&turned, true), (&mids, false)] {
                let what = format!("{kind:?} windows {centres:?} together {together} {picks:?}");
                let b = wall_with_close_windows(0.0, CORNER_CUT_AT, centres);
                let removed = window_blends_removed(&b, picks, kind, size, together, &what)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                println!("{what}: {removed}, expected {expected}");
                assert!(
                    (removed - expected).abs() < 1e-6,
                    "{what}: removed {removed}, expected {expected}"
                );
            }
        }
    }
}

/// Two windows' top and bottom edges chamfered in one feature. At 2.8 the chamfers build as if
/// the ceilings went on, and take [`window_chamfer_removed`] each. At 2.6001, a hair past the
/// corner cuts, the second window's chamfer is refused once the first's are built, in one
/// feature as in a feature an edge: in one feature the part is then untouched, never a wrong
/// solid.
#[test]
fn two_close_windows_chamfered_in_one_feature_are_right_or_untouched() {
    fixes();
    for centres in [[-17.0, 17.0], [0.0, 31.0]] {
        let mids: Vec<[f64; 3]> = centres
            .iter()
            .flat_map(|&y| [[0.0, y, CEILING], [0.0, y, 15.0]])
            .collect();
        let b = wall_with_close_windows(0.0, CORNER_CUT_AT, &centres);
        let removed = window_blends_removed(&b, &mids, Blend::Chamfer, 2.8, true, "2.8").unwrap();
        let expected = 4.0 * window_chamfer_removed(0.0, 2.8);
        assert!(
            (removed - expected).abs() < 1e-6,
            "{centres:?}: {removed}, expected {expected}"
        );
        let b = wall_with_close_windows(0.0, CORNER_CUT_AT, &centres);
        let before = b.volume(1e-10).unwrap();
        let got = window_blends_removed(&b, &mids, Blend::Chamfer, 2.6001, true, "2.6001");
        assert!(got.is_err(), "{centres:?}: {got:?}");
        assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9);
    }
}

/// A box from x = 0 and y = -35 and z = 0 of `size`, with a window cut along z for each of
/// `windows`: its outline in (x, y) and the z it runs between.
fn wall_with_outlines(size: [f64; 3], windows: &[(&[[f64; 2]], [f64; 2])]) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let mut wall = make_box([0.0, -35.0, 0.0], size).unwrap();
    for (outline, [low, high]) in windows {
        let lines: Vec<Curve> = (0..outline.len())
            .map(|i| {
                let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                Curve::Line {
                    start: [a[0], a[1], *low],
                    end: [b[0], b[1], *low],
                }
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let tool = extrude(&lines, up, high - low, 0.0, DraftCorner::default(), true).unwrap();
        wall = boolean(wall, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    wall
}

/// What a round `r` of a window's edge on x = 0 takes, cut off by the window's walls carried
/// on: `width(x)` is the window's width at depth x. At x = r (1 - sin t) the round's section is
/// r (1 - cos t) tall. Midpoint rule on 200000 points.
fn round_between_walls(r: f64, width: impl Fn(f64) -> f64) -> f64 {
    let n = 200_000_u32;
    let step = std::f64::consts::FRAC_PI_2 / f64::from(n);
    (0..n)
        .map(|i| {
            let t = (f64::from(i) + 0.5) * step;
            let (sin, cos) = (det::sin(t), det::cos(t));
            r * (1.0 - cos) * width(r * (1.0 - sin)) * r * cos * step
        })
        .sum()
}

/// Three windows in a row at one height, 0.5 and 3.141 of wall between them, the tops of the
/// first two rounded in one feature: each takes its own round and the third window's top, which
/// nobody picked, stays sharp. The walls between the windows, taken away and given back for the
/// first round, had left the third's top with the mark of the second's, and it was rounded too
/// (found in the review of solidcraft#34873).
#[test]
fn a_window_s_top_nobody_picked_stays_sharp_beside_two_that_are_rounded() {
    fixes();
    let r = 3.49;
    let (low, high) = (11.212, 17.862);
    let first = [
        [-1.0, -20.0],
        [3.4, -20.0],
        [5.1, -18.759],
        [5.1, -16.301],
        [3.4, -15.06],
        [-1.0, -15.06],
    ];
    let second = [
        [-1.0, -14.56],
        [3.56, -14.56],
        [5.1, -14.329],
        [5.1, -10.261],
        [3.56, -10.03],
        [-1.0, -10.03],
    ];
    let third = [
        [-1.0, -6.889],
        [3.55, -6.889],
        [5.1, -5.3855],
        [5.1, -4.0025],
        [3.55, -2.499],
        [-1.0, -2.499],
    ];
    let expected = round_between_walls(r, |x| 4.94 - 2.0 * (x - 3.4).max(0.0) * 1.241 / 1.7)
        + round_between_walls(r, |_| 4.53);
    let mids = [[0.0, -17.53, high], [0.0, -12.295, high]];
    let turned = [mids[1], mids[0]];
    for (picks, together) in [(&mids, true), (&turned, true), (&mids, false)] {
        let what = format!("together {together} {picks:?}");
        let b = wall_with_outlines(
            [4.1, 47.501, 40.0],
            &[
                (&first, [low, high]),
                (&second, [low, high]),
                (&third, [low, high]),
            ],
        );
        let removed = window_blends_removed(&b, picks, Blend::Round, r, together, &what)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        println!("{what}: {removed}, expected {expected}");
        assert!(
            (removed - expected).abs() < 1e-6,
            "{what}: removed {removed}, expected {expected}"
        );
        // the third window's top, whole and sharp
        edge_at(&b, [0.0, -4.694, high]);
    }
}

/// A window's top and the bottom of the window above it, `web` of wall between them, rounded in
/// one feature. With less wall than the round's size each round takes the other's edge: refused,
/// the part untouched. With more, the feature is what a feature per edge is, or refused. The
/// second round was built on what the first had left of its edge, and was missing where the
/// first one ran (found in the review of solidcraft#34873).
#[test]
fn two_window_rounds_across_a_thin_web_are_refused_not_built_in_part() {
    fixes();
    let r = 3.01;
    let top = 13.505;
    let lower = [
        [-1.0, -20.0],
        [2.31, -20.0],
        [4.8, -18.1823],
        [4.8, -17.3477],
        [2.31, -15.53],
        [-1.0, -15.53],
    ];
    let upper = [
        [-1.0, -20.0],
        [1.14, -20.0],
        [4.8, -20.9882],
        [4.8, -11.7918],
        [1.14, -12.78],
        [-1.0, -12.78],
    ];
    for web in [1.806, 2.9, 3.2, 5.0, 6.5] {
        let make = || {
            wall_with_outlines(
                [3.8, 37.22, 42.5],
                &[
                    (&lower, [top - 3.19, top]),
                    (&upper, [top + web, top + web + 3.19]),
                ],
            )
        };
        let mids = [[0.0, -17.765, top], [0.0, -16.39, top + web]];
        let turned = [mids[1], mids[0]];
        for picks in [&mids, &turned] {
            let what = format!("web {web} {picks:?}");
            let b = make();
            let before = b.volume(1e-10).unwrap();
            let got = window_blends_removed(&b, picks, Blend::Round, r, true, &what);
            println!("{what}: {got:?}");
            let Ok(removed) = got else {
                assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9, "{what}");
                continue;
            };
            assert!(web > r, "{what}: built, removed {removed}");
            let apart: Vec<f64> = [&mids, &turned]
                .iter()
                .filter_map(|p| {
                    window_blends_removed(&make(), *p, Blend::Round, r, false, &what).ok()
                })
                .collect();
            println!("{what}: apart {apart:?}");
            assert!(
                apart.iter().any(|a| (a - removed).abs() < 1e-6),
                "{what}: removed {removed}, a feature per edge {apart:?}"
            );
        }
    }
}

/// [`wall_with_window`] with straight sides, its outer face waving by about `wave` along y with
/// a period of 30 (x = wave sin(pi y / 15)), so the middle of the window's top edge lies on the
/// line between its ends.
fn waving_wall_with_window(wave: f64) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    // a cubic whose points stand at their own knots' averages: y runs evenly along it
    let spans = 24_u32;
    let mut knots = vec![0.0; 3];
    knots.extend((0..=spans).map(|i| f64::from(i) / f64::from(spans)));
    knots.extend([1.0; 3]);
    let points: Vec<[f64; 4]> = (0..knots.len() - 4)
        .map(|i| {
            let y = -30.0 + 60.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
            let x = wave * det::sin(PI * y / 15.0);
            [x, y, 0.0, 1.0]
        })
        .collect();
    let ends = [points[0], points[points.len() - 1]].map(|[x, y, z, _]| [x, y, z]);
    let far = [[WALL, 30.0, 0.0], [WALL, -30.0, 0.0]];
    let line = |start, end| Curve::Line { start, end };
    let outline = [
        Curve::Nurbs {
            degree: 3,
            points,
            knots,
        },
        line(ends[1], far[0]),
        line(far[0], far[1]),
        line(far[1], ends[0]),
    ];
    let up = [0.0, 0.0, 1.0];
    let wall = extrude(&outline, up, 60.0, 0.0, DraftCorner::default(), true).unwrap();
    let window = window_cutter(0.0, CORNER_CUT_AT, 0.0);
    boolean(wall, window, BooleanOp::Subtract).unwrap().unwrap()
}

/// The outer top edge of a window in a face that waves is no straight edge, though its middle
/// lies on the line between its ends: its round is refused, as without the build between square
/// walls, and the part untouched. Taken for straight, the round stopped short of one of the
/// window's sides (found in the review of solidcraft#34873). With no wave the same wall's round
/// builds, cut off by the window's walls.
#[test]
fn a_round_along_a_waving_edge_is_not_built_as_a_straight_one() {
    fixes();
    let r = 2.8;
    for wave in [0.0, 0.01, 0.05] {
        let b = waving_wall_with_window(wave);
        let before = b.volume(1e-10).unwrap();
        let mids = [[0.0, 0.0, CEILING]];
        let what = format!("wave {wave}");
        let got = window_blends_removed(&b, &mids, Blend::Round, r, true, &what);
        println!("{what}: {got:?}");
        if wave > 0.0 {
            assert!(got.is_err(), "{what}: {got:?}");
            assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9, "{what}");
            continue;
        }
        let expected = window_blend_cut_off_removed(0.0, CORNER_CUT_AT, r, |x: f64| {
            r - (r * r - (r - x) * (r - x)).max(0.0).sqrt()
        });
        let removed = got.unwrap();
        assert!(
            (removed - expected).abs() < 1e-6,
            "{what}: {removed}, expected {expected}"
        );
    }
}

/// The window's whole rim, top, bottom and both sides, 2.8 on each edge. Chamfered in one
/// feature it takes the ring's closed form: `120 d^2 / 2` over the four edges' 120 and
/// `4 d^3 / 3` at the four corners, where the chamfers meet in a mitre. Rounded in one feature
/// it is refused, the part untouched: a feature an edge does build, but the corners then depend
/// on the order of the features, and none of them is the mitre that one feature means.
#[test]
fn a_window_s_whole_rim_is_chamfered_exactly_and_never_rounded_wrong() {
    fixes();
    let d = 2.8;
    let rim = [
        [0.0, 0.0, CEILING],
        [0.0, 0.0, 15.0],
        [0.0, 15.0, 30.0],
        [0.0, -15.0, 30.0],
    ];
    let b = wall_with_window(0.0, CORNER_CUT_AT);
    let removed = window_blends_removed(&b, &rim, Blend::Chamfer, d, true, "rim").unwrap();
    let expected = 60.0 * d * d + 4.0 * det::powi(d, 3) / 3.0;
    assert!(
        (removed - expected).abs() < 1e-6,
        "{removed}, expected {expected}"
    );
    let b = wall_with_window(0.0, CORNER_CUT_AT);
    let before = b.volume(1e-10).unwrap();
    let got = window_blends_removed(&b, &rim, Blend::Round, d, true, "rim");
    assert!(got.is_err(), "{got:?}");
    assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9);
}

/// #27668: a chamfer of the wall's thickness or more is still refused: its rail leaves the
/// ceiling across the wall's far face, out of the body, and an end across that face is not
/// built. It failed with "Fillet Solver Error: Unable to Process Rollover" (3.0 on the window
/// with filled corners) or "Fillet Corner Error: Corner Geometry Computation Failure", naming
/// no size, with whole corners too. The refusal names a size that builds: the thickness less
/// the fit margin where no boundary of the ceiling bounds the chamfer between the edge's ends
/// (m = 0.2, and the window with whole corners), the depth of the corner cuts less the margin
/// where they do (m = 0).
#[test]
fn a_window_chamfer_of_the_wall_s_thickness_or_more_names_a_size_that_fits() {
    fixes();
    for (m, cut_at, sizes, fits, faces) in [
        (0.2, CORNER_CUT_AT, &[3.0, 3.2, 5.0][..], WALL - 0.01, 15),
        (0.2, WALL, &[3.2, 5.0][..], WALL - 0.01, 11),
        (0.0, CORNER_CUT_AT, &[3.2][..], CORNER_CUT_AT - 0.01, 13),
    ] {
        for &d in sizes {
            let (fit, kind, why) = window_blend_refusal(m, cut_at, Blend::Chamfer, d);
            assert_eq!((kind, why), (FitKind::Distance, RoomReason::RailLeavesFace));
            assert!(
                (fit - fits).abs() < 1e-6,
                "m {m} cut_at {cut_at} d {d}: fit {fit}"
            );
            assert_window_chamfer_builds(m, cut_at, fit, faces);
        }
    }
}

/// The tube of #27668, of my own making: outer radius 45.5, wall 3, 180 tall, with a window
/// cut by a box 30 wide and 150 tall from outside to the plane x = `-45.5 + depth + 4.5`
/// (the box starts at x = -50 and is `depth` long).
///
/// With `depth` 10 the box's inner corners (-40, +-15) lie inside the wall (at radius
/// sqrt(1825) = 42.72, between 42.5 and 45.5): the window's ceiling ends there at a sliver of
/// the box's end plane, 0.64 wide, and the wall behind it is 0.22 thick. With 11 the box
/// passes through the wall and the window has whole sides.
fn tube_with_window(depth: f64) -> Body {
    let outer = make_cylinder([0.0, 0.0, 0.0], TUBE_RADIUS, 180.0).unwrap();
    let inner = make_cylinder([0.0, 0.0, 0.0], TUBE_RADIUS - WALL, 180.0).unwrap();
    let tube = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
    let cutter = make_box([-50.0, -15.0, 15.0], [depth, 30.0, 150.0]).unwrap();
    boolean(tube, cutter, BooleanOp::Subtract).unwrap().unwrap()
}

/// The tube's outer radius in [`tube_with_window`].
const TUBE_RADIUS: f64 = 45.5;

/// The size at which a blend of the tube window's outer top edge reaches the box's inner
/// corners with depth 10: the outer radius less the corners' radius, 2.77998.
fn tube_blend_reaches_the_slivers() -> f64 {
    TUBE_RADIUS - 40.0_f64.hypot(15.0)
}

/// What an equal chamfer `d` of the tube window's outer top edge (radius 45.5, z = 165) takes
/// as if the ceiling went on: the wedge `rho > 45.5 - d + (z - 165)` over the edge between
/// the planes of the window's sides, `|y| < 15`. At radius `rho` it is `rho - (45.5 - d)` tall
/// over an arc `2 rho asin(15 / rho)` long; integrated over `rho` by Simpson's rule (the
/// integrand is smooth; 2000 panels leave an error far below the test's).
fn tube_chamfer_removed(d: f64) -> f64 {
    let (lo, hi) = (TUBE_RADIUS - d, TUBE_RADIUS);
    let f = |rho: f64| 2.0 * rho * (15.0 / rho).asin() * (rho - lo);
    let n = 2000;
    let h = (hi - lo) / f64::from(n);
    let mut sum = f(lo) + f(hi);
    for i in 1..n {
        let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += weight * f(lo + f64::from(i) * h);
    }
    sum * h / 3.0
}

/// #27668 on the tube it was reported on: the chamfer of the window's outer top edge past
/// 2.77998, where its rail on the ceiling reaches the slivers of the box's end plane before
/// the window's sides, past the ends of the chamfered edge. It was refused with "Fillet Solver
/// Error: Unable to Process Rollover" (and as a leaking trim just past that size). It builds
/// as if the ceiling went on, up to the wall's thickness: valid and closed, the closed form's
/// volume, and 13 faces, the 11 of a chamfer that stays on the ceiling and a shelf on each
/// sliver's wall. The chamfers that stay on the ceiling, and those of the window with whole
/// sides (depth 11, 9 faces), build as before.
#[test]
fn a_tube_window_chamfer_past_its_slivers_builds_as_if_the_ceiling_went_on() {
    fixes();
    let limit = tube_blend_reaches_the_slivers();
    assert!((limit - 2.779_981_273).abs() < 1e-9, "limit {limit}");
    for (depth, d, faces) in [
        (10.0, 2.5, 11),
        (10.0, 2.7775, 11),
        (10.0, 2.7805, 13),
        (10.0, 2.8, 13),
        (10.0, 2.9, 13),
        (10.0, 2.99, 13),
        (11.0, 2.9, 9),
        (11.0, 2.99, 9),
    ] {
        let what = format!("depth {depth} d {d}");
        let b = tube_with_window(depth);
        let before = b.volume(1e-10).unwrap();
        let shells = common::kernel_copy(&b).1.shells().len();
        let e = edge_at(&b, [-TUBE_RADIUS, 0.0, 165.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{what}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {report}");
        let removed = before - b.volume(1e-10).unwrap();
        let expected = tube_chamfer_removed(d);
        assert!(
            (removed - expected).abs() < 1e-5,
            "{what}: removed {removed}, expected {expected}"
        );
        let (_, brep) = common::kernel_copy(&b);
        assert_eq!(brep.shells().len(), shells, "{what}: shells");
        assert_eq!(brep.face_list().len(), faces, "{what}: faces");
    }
}

/// #27668 on the tube: what is not built names a size that builds. A round past the slivers
/// (its face would meet the shelf tangentially) names a radius under the one at which its rail
/// reaches them: the size next under that bound that a search for the largest takes (its steps
/// are 0.001 for a round asked at 2.9), inside the fit margin (#27832). The chamfer 2.78, whose
/// rail passes the slivers' ends by 0.00002, within the solver's tolerance (no shelf that small
/// is made), names that bound less the fit margin; a chamfer of the wall's thickness or more
/// names the thickness less the margin. All failed naming no size.
#[test]
fn a_tube_window_blend_that_is_not_built_names_a_size_that_fits() {
    fixes();
    for (kind, size, fit_kind, why, fits) in [
        (
            Blend::Round,
            2.9,
            FitKind::Radius,
            RoomReason::RunsIntoMaterial,
            (tube_blend_reaches_the_slivers() / solidcore_ops::fit_step(2.9)).floor()
                * solidcore_ops::fit_step(2.9),
        ),
        (
            Blend::Chamfer,
            2.78,
            FitKind::Distance,
            RoomReason::RunsIntoMaterial,
            tube_blend_reaches_the_slivers() - 0.01,
        ),
        (
            Blend::Chamfer,
            3.2,
            FitKind::Distance,
            RoomReason::RailLeavesFace,
            WALL - 0.01,
        ),
    ] {
        let b = tube_with_window(10.0);
        let e = edge_at(&b, [-TUBE_RADIUS, 0.0, 165.0]);
        match blend(&b, kind, &[e], &[size], &[], Corners::Filled) {
            Err(Error::TooLarge {
                size: fit,
                kind: named,
                why: Some(reason),
                builds: true,
                ..
            }) => {
                assert_eq!((named, reason), (fit_kind, why), "{kind:?} {size}");
                assert!((fit - fits).abs() < 1e-6, "{kind:?} {size}: fit {fit}");
            }
            other => panic!("{kind:?} {size}: {other:?}"),
        }
    }
}

/// The kernel's own call (`fillet_edges_per_edge`, which SolidCraft's ops do not make with
/// blends of two kinds) on the outer top edges of the windows of `b` whose middles are at
/// `middles`, each blend of `kinds` (linear, a chamfer, or circular, a round) of `sizes`, under
/// `token`; with the kernel's edges blended.
fn kernel_window_blends(
    b: &Body,
    middles: &[f64],
    kinds: &[solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType],
    sizes: &[f64],
    token: Option<solidcore::kernel::CancelToken>,
) -> (solidcore::Result<()>, Vec<solidcore::EdgeId>) {
    use solidcore::blend::fillet_executive::api::fillet_edges_per_edge;
    let indices: Vec<usize> = middles
        .iter()
        .map(|&y| edge_at(b, [0.0, y, CEILING]))
        .collect();
    let (mut k, mut brep) = common::kernel_copy(b);
    if let Some(token) = token {
        k.set_cancel_token(token);
    }
    let edges: Vec<_> = indices.iter().map(|&i| brep.edge_list()[i]).collect();
    let result = fillet_edges_per_edge(&mut k, &mut brep, &edges, sizes, kinds, 1, 1.0);
    (result, edges)
}

/// #27668, a cancellation: the refusal of a window round past its filled corners
/// ([`a_window_round_past_its_filled_corners_names_the_radius_that_fits`]) sizes the round after
/// its build has failed, and the sizing polls the kernel at each of its drops. Cancelled at any
/// of the call's last 64 polls (the sizing's), the kernel's call returns the cancellation, not the
/// build's failure. (SolidCraft's ops return `Cancelled` for any call the token stopped, so the
/// kernel's own call is made.)
#[test]
fn a_window_round_cancelled_while_its_refusal_is_sized_is_cancelled() {
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType as Kind;
    use solidcore::kernel::CancelToken;
    let b = wall_with_window(0.2, CORNER_CUT_AT);
    let round = |token: CancelToken| {
        kernel_window_blends(&b, &[0.0], &[Kind::Circular], &[2.8], Some(token)).0
    };
    let counting = CancelToken::after_polls(u64::MAX);
    let refused = round(counting.clone()).unwrap_err();
    assert!(
        matches!(
            refused,
            solidcore::SolidError::FilletRefused {
                reason: Some(solidcore::blend::fillet_executive::NoRoomReason::RoundIntoMaterial),
                ..
            }
        ),
        "{refused:?}"
    );
    let total = counting.polls().unwrap();
    let wrong: Vec<(u64, String)> = (total.saturating_sub(63)..=total)
        .filter_map(|n| match round(CancelToken::after_polls(n)) {
            Err(e) if e.is_cancelled() => None,
            other => Some((n, format!("{other:?}"))),
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "of {total} polls, not cancelled at {:?}: {:?}",
        wrong.iter().map(|w| w.0).collect::<Vec<_>>(),
        wrong.first()
    );
}

/// #27668, two windows in one wall, chamfered in one call: the first window's corners cut at
/// 2.4, so its chamfer 2.8 builds past them; the second's at 2.6, so its chamfer 2.6001 is a hair
/// past them, where the shelf it would leave is smaller than the tolerance it is sewn to and
/// their trim does not sew. The trim's failure is on the second window's edge: the refusal names
/// that edge and its size, 2.6 less the fit margin, which builds with the first window's 2.8.
/// It named the first window's edge, which builds, and its 2.39.
#[test]
fn of_two_window_chamfers_the_one_a_hair_past_its_corners_is_named() {
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType as Kind;
    let b = wall_with_windows(0.2, &[2.4, CORNER_CUT_AT]);
    let chamfers = |sizes: &[f64]| {
        kernel_window_blends(&b, &[0.0, 60.0], &[Kind::Linear, Kind::Linear], sizes, None)
    };
    let (refused, edges) = chamfers(&[2.8, 2.6001]);
    let Err(solidcore::SolidError::FilletRefused {
        reason: Some(solidcore::blend::fillet_executive::NoRoomReason::RailRunsPastFaceIntoMaterial),
        fit,
        ..
    }) = refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(fit.edge, Some(edges[1]), "{fit:?}");
    assert!((fit.size - (CORNER_CUT_AT - 0.01)).abs() < 1e-6, "{fit:?}");
    chamfers(&[2.8, fit.size]).0.unwrap();
}

/// #27668, two windows in one wall, chamfered in one call: the first window's corners cut at
/// 2.4, so its chamfer 2.8 builds past them, built as if its ceiling went on; the second window
/// has whole corners, and its chamfer 3.2, past the wall's thickness, has its rail leave the
/// ceiling out of the body, where its build fails. The refusal is the second window's: its rail
/// leaves its face, naming its edge and the thickness less the fit margin, which builds with the
/// first window's 2.8. It named the first window's edge, which builds, as running into the
/// material.
#[test]
fn of_two_window_chamfers_the_one_past_the_wall_is_named() {
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType as Kind;
    let b = wall_with_windows(0.2, &[2.4, WALL]);
    let chamfers = |sizes: &[f64]| {
        kernel_window_blends(&b, &[0.0, 60.0], &[Kind::Linear, Kind::Linear], sizes, None)
    };
    let (refused, edges) = chamfers(&[2.8, 3.2]);
    let Err(solidcore::SolidError::FilletRefused {
        reason: Some(solidcore::blend::fillet_executive::NoRoomReason::RailLeavesFace),
        fit,
        ..
    }) = refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(fit.edge, Some(edges[1]), "{fit:?}");
    assert!((fit.size - (WALL - 0.01)).abs() < 1e-6, "{fit:?}");
    chamfers(&[2.8, fit.size]).0.unwrap();
}

/// The block of the kernel case `report-chamfer-wider-than-a-round-the-edge-ends-on` (its body
/// `b2`, 14448), whose top edge through (14, 7.906, 29) ends on a 5 mm cove and a 5 mm round, joined
/// with [`wall_with_window`] (m 0.2, corners cut at `cut_at`) moved 200 along y, clear of it; with
/// the block's edge and the window's outer top edge.
fn block_beside_window_wall(cut_at: f64) -> (Body, usize, usize) {
    use solidcore::query::api_queries::edge_closest_point;
    use std::io::Read;
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "report-chamfer-wider-than-a-round-the-edge-ends-on.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let mut records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: solidcore_record::brep::Brep =
        serde_json::from_value(records["b2"].take()).unwrap();
    let (block, _) = Body::from_record(&record, true).unwrap();
    let wall = wall_with_window(0.2, cut_at);
    let mut by = [[0.0; 4]; 4];
    for (i, row) in by.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    by[3][1] = 200.0;
    wall.transform(&by).unwrap();
    let b = boolean(block, wall, BooleanOp::Union).unwrap().unwrap();
    let (k, brep) = common::kernel_copy(&b);
    let q = solidcore::Vec3::new(14.0, 7.906_404_014_109_142_5, 29.0);
    let distance = |i: usize| {
        edge_closest_point(&k, &brep, brep.edge_list()[i], q)
            .unwrap()
            .closest
            .distance
    };
    let block_edge = (0..brep.edge_list().len())
        .min_by(|&a, &c| distance(a).total_cmp(&distance(c)))
        .unwrap();
    let window_edge = edge_at(&b, [0.0, 200.0, CEILING]);
    (b, block_edge, window_edge)
}

/// #27668, a trim failure noted on no edge: one call chamfers the block's edge 1.9, whose trim
/// does not cut the body (alone, SolidCraft's run-out builds it), and a window's edge 2.8 past
/// its corners cut at 2.4, which builds alone. Their trim fails with no edge noted, so the
/// failure is no blend's: the call fails with the trim's failure. It was refused as the
/// window's chamfer running into the material, naming 2.39, which the window does not need.
#[test]
fn a_trim_failure_on_no_edge_names_no_window_chamfer() {
    fixes();
    let chamfer = |edges: &[usize], sizes: &[f64]| {
        let (b, block_edge, window_edge) = block_beside_window_wall(2.4);
        let edges: Vec<usize> = edges
            .iter()
            .map(|&i| [block_edge, window_edge][i])
            .collect();
        let before = common::volume(&b);
        let made = blend_with(
            &b,
            Blend::Chamfer,
            &edges,
            sizes,
            &[],
            Corners::Filled,
            BlendOptions::default(),
        );
        (made.map(drop), before - common::volume(&b))
    };
    // alone, each builds: the block's chamfer takes 25.8 * 1.9^2 / 2, the window's its wedge
    let (made, removed) = chamfer(&[0], &[1.9]);
    made.unwrap();
    assert!((removed - 25.8 * 1.9 * 1.9 / 2.0).abs() < 1e-6, "{removed}");
    let (made, removed) = chamfer(&[1], &[2.8]);
    made.unwrap();
    assert!(
        (removed - window_chamfer_removed(0.2, 2.8)).abs() < 1e-6,
        "{removed}"
    );
    for (edges, sizes) in [([0, 1], [1.9, 2.8]), ([1, 0], [2.8, 1.9])] {
        let (made, removed) = chamfer(&edges, &sizes);
        assert!(
            matches!(made, Err(Error::BlendFailed { .. })),
            "{edges:?} {sizes:?}: {made:?}"
        );
        assert!(removed.abs() < 1e-9, "{edges:?}: {removed}");
    }
}

/// The pocket's floor in [`sloped_pocket`]: z = 4 + 0.75 (y - 10), from y = 10 to 26 (a 3-4-5
/// slope: 1.25 along it per unit of y).
fn pocket_floor(y: f64) -> f64 {
    4.0 + 0.75 * (y - 10.0)
}

/// The radius of [`sloped_pocket`]'s foot round in [`pocket_top_round`].
const FOOT: f64 = 2.3;

/// A block x -20..20, y 0..40, z 0..20 with a pocket cut in from its face x = 20: the pocket's
/// end wall x = 5, its side walls y = 10 and y = 26 and its floor [`pocket_floor`]. The end
/// wall's foot (x = 5 on the floor) is rounded `r1`, a concave round: the cylinder of radius
/// `r1` whose axis runs `r1` from the end wall and the floor, at x = 5 + r1 and
/// z = [`pocket_floor`] + 1.25 r1. Its rail on the end wall is that line at x = 5, which meets
/// the side wall y = 26 at z = 16 + 1.25 r1 (18.875 at r1 = 2.3).
fn sloped_pocket(r1: f64) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let block = make_box([-20.0, 0.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
    // the pocket's section in the plane x = 5, swept to x = 25, through the block's face x = 20
    let at = |y: f64, z: f64| [5.0, y, z];
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let section = [
        line(at(10.0, 24.0), at(10.0, pocket_floor(10.0))),
        line(at(10.0, pocket_floor(10.0)), at(26.0, pocket_floor(26.0))),
        line(at(26.0, pocket_floor(26.0)), at(26.0, 24.0)),
        line(at(26.0, 24.0), at(10.0, 24.0)),
    ];
    let pocket = extrude(
        &section,
        [1.0, 0.0, 0.0],
        20.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let b = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let foot = edge_at(&b, [5.0, 18.0, pocket_floor(18.0)]);
    blend(&b, Blend::Round, &[foot], &[r1], &[], Corners::Filled).unwrap();
    b
}

/// The end wall's top edge (x = 5, z = 20, y 10..26) of [`sloped_pocket`] with its foot rounded
/// [`FOOT`], rounded `r` (SolidCraft #29742, of the same kind: a trough cut and its end's foot
/// rounded, then the end wall's top edge rounded).
fn pocket_top_round(r: f64) -> Result<Body, Error> {
    let b = sloped_pocket(FOOT);
    let e = edge_at(&b, [5.0, 18.0, 20.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).map(|_| b)
}

/// The ball of [`pocket_top_round`]'s round `r` with its centre at height y: the centre
/// (x, y, 20 - r) under the top face, and its contact on the end wall or on the foot round.
/// In the plane x = const the foot round's axis is the line z = [`pocket_floor`] + 1.25 FOOT,
/// whose unit normal up the end wall is n = (-0.6, 0.8) (in y, z); the centre's height h above
/// that line along n decides. Where h >= 0 the ball touches the end wall at (5, y, 20 - r) (the
/// foot round's rail on the wall lies lower); where h < 0 it has rolled onto the foot round: its
/// centre lies FOOT + r from the axis, at x = 5 + FOOT - sqrt((FOOT + r)^2 - h^2), and touches
/// the round r along the way back to the axis. `h` is 0 at y = 26 - (r - 1.125) / 0.75.
fn pocket_ball(r: f64, y: f64) -> ([f64; 3], [f64; 3]) {
    let h = -0.6 * (y - 10.0) + 0.8 * (20.0 - r - pocket_floor(10.0) - 1.25 * FOOT);
    if h >= 0.0 {
        return ([5.0 - r, y, 20.0 - r], [5.0, y, 20.0 - r]);
    }
    let reach = FOOT + r;
    let dx = -(reach * reach - h * h).sqrt();
    let c = [5.0 + FOOT + dx, y, 20.0 - r];
    // the centre less the axis's nearest point: (dx, h n)
    let w = [dx, h * -0.6, h * 0.8];
    let t = [
        c[0] - w[0] * r / reach,
        c[1] - w[1] * r / reach,
        c[2] - w[2] * r / reach,
    ];
    (c, t)
}

/// #29742: a round of the pocket's end wall's top edge larger than 1.125, whose ball rolls off
/// the end wall onto the earlier foot round from y = 26 - (r - 1.125) / 0.75 on, before it ends
/// at the side wall y = 26 (an End on its end face, whose rail on the top face ends past the
/// end of the side wall's top edge, on that edge's line continued). The rollover traces the
/// round again from the ball at the End's rail end on the foot round, which lies further out
/// along x than the ball before it (`pocket_ball`); the End's other rail end, on the top face,
/// is found again on the rail traced again. It stayed at the ball before the rollover, 0.0066
/// off the new round at r = 1.4, and the end rib between the two failed (status 1001, then
/// refused as too large naming 1.124, though 1.2, rolled over by 0.0005 only, built).
///
/// Built and valid, its rails the closed form's contacts (`pocket_ball`): on the end wall,
/// on the top face, on the foot round, and the End's rail end on the top face at y = 26; its
/// volume that of 16 lengths of the round's section r^2 (1 - pi / 4) (both Ends are cut by
/// their side walls' planes, square to the edge) less what the rolled piece leaves: at most
/// its length l = (r - 1.125) / 0.75 times the ball's shift d = x(26) - (5 - r) times the
/// section's boundary there (the ball's quarter arc and the end wall, pi r / 2 + r), the strip
/// the shifted ball sweeps. At r 1, which does not roll over, exactly that volume.
#[test]
fn a_top_round_rolling_onto_an_earlier_foot_round_before_its_end_builds() {
    use std::f64::consts::PI;
    fixes();
    let before = sloped_pocket(FOOT).volume(1e-9).unwrap();
    for r in [1.0, 1.2, 1.4, 1.6, 2.0] {
        let b = pocket_top_round(r).unwrap_or_else(|err| panic!("r {r}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let (k, brep) = common::kernel_copy(&b);
        let tolerance = brep.tolerance();
        let on_rail = |p: [f64; 3], what: &str| {
            let q = solidcore::Vec3::new(p[0], p[1], p[2]);
            let distance = brep
                .edge_list()
                .iter()
                .map(|&e| {
                    solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q)
                        .unwrap()
                        .closest
                        .distance
                })
                .fold(f64::INFINITY, f64::min);
            assert!(
                distance < tolerance,
                "r {r}: {what} {p:?} is {distance} from the nearest edge (tolerance {tolerance})"
            );
        };
        let rolls_at = 26.0 - (r - 1.125) / 0.75;
        for y in [12.0, 18.0, rolls_at.min(26.0) - 0.5] {
            let (c, t) = pocket_ball(r, y);
            on_rail([c[0], y, 20.0], "the contact on the top face");
            on_rail(t, "the contact on the end wall");
        }
        // the End's rail end on the top face, where the ball touches it at y = 26
        let (c, _) = pocket_ball(r, 26.0);
        on_rail([c[0], 26.0, 20.0], "the End's rail end on the top face");
        let section = r * r * (1.0 - PI / 4.0);
        let removed = before - b.volume(1e-9).unwrap();
        if rolls_at < 26.0 {
            for f in [0.25, 0.5, 0.75] {
                let (c, t) = pocket_ball(r, rolls_at + (26.0 - rolls_at) * f);
                on_rail([c[0], c[1], 20.0], "the contact on the top face, rolled");
                on_rail(t, "the contact on the foot round");
            }
            let shift = c[0] - (5.0 - r);
            let bound = (26.0 - rolls_at) * shift * (PI * r / 2.0 + r);
            assert!(
                (removed - 16.0 * section).abs() <= bound,
                "r {r}: removed {removed}, 16 sections {} (bound {bound})",
                16.0 * section
            );
        } else {
            assert!(
                (removed - 16.0 * section).abs() < 1e-6,
                "r {r}: removed {removed}, 16 sections {}",
                16.0 * section
            );
        }
    }
}

/// SolidCraft #44157: a round whose edge ends where an earlier round of the block's lower edge
/// ends too, at one point with the end face. The ball rolls off the earlier round onto the
/// bottom just before that point, and the end face cuts it past it.
///
/// A block of 30 x 30 x 20 has its lower front edge rounded R = 4 and is cut by the plane
/// (x - 30) + (y - 4) = k z, through the point (30, 4, 0) where that round ends on the face
/// x = 30. The edge of that face along the front and the round is then rounded r: the two faces
/// at it are square to each other all along, so its section is the corner of a square less a
/// quarter disc, of area a = r^2 (1 - pi / 4) and first moment m = r^3 (5/6 - pi / 4) about
/// either side. The round takes 16 a along the front, pi / 2 (R a - m) round the earlier round's
/// axis (Pappus), and (1 + k) m past it, where the section at depth z under the corner's sides
/// runs on for (30 - x) + k z to the end face.
///
/// At k = 1 the rails end on the end face at one ball. The end was refused there, and is built
/// at the other slopes as before.
#[test]
fn a_round_ending_at_one_point_with_an_earlier_round_and_the_end_face_builds() {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};
    fixes();
    for (k, off) in [
        (0.3, 0.0),
        (1.0, 0.0),
        (1.0, 1e-7),
        (1.0, -1e-7),
        (2.0, 0.0),
    ] {
        for r in [0.5, 1.0, 3.0] {
            let b = make_box([0.0; 3], [30.0, 30.0, 20.0]).unwrap();
            let front = edge_at(&b, [15.0, 0.0, 0.0]);
            blend(&b, Blend::Round, &[front], &[4.0], &[], Corners::Filled).unwrap();
            // the tool: a slab over the plane, swept along the plane's line (0, k, 1)
            let (l, n) = (det::sqrt(1.0 + k * k), det::sqrt(2.0 + k * k));
            let along = [0.0, k / l, 1.0 / l];
            let up = [1.0 / n, 1.0 / n, -k / n];
            let side = [
                up[1] * along[2] - up[2] * along[1],
                up[2] * along[0] - up[0] * along[2],
                up[0] * along[1] - up[1] * along[0],
            ];
            let start = [30.0, 4.0 + off, 0.0];
            let at = |s: f64, u: f64| -> [f64; 3] {
                [0, 1, 2].map(|i| start[i] - 40.0 * along[i] + s * side[i] + u * up[i])
            };
            let c = [
                at(-90.0, 0.0),
                at(90.0, 0.0),
                at(90.0, 90.0),
                at(-90.0, 90.0),
            ];
            let outline: Vec<Curve> = (0..4)
                .map(|i| Curve::Line {
                    start: c[i],
                    end: c[(i + 1) % 4],
                })
                .collect();
            let tool = extrude(&outline, along, 120.0, 0.0, DraftCorner::Curvature, true).unwrap();
            let b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
            let before = b.volume(1e-10).unwrap();
            let middle = 4.0 * (1.0 - FRAC_1_SQRT_2);
            let edges = [
                edge_at(&b, [30.0, 0.0, 12.0]),
                edge_at(&b, [30.0, middle, middle]),
            ];
            blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("k {k} off {off} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "k {k} off {off} r {r}: {report}");
            let a = r * r * (1.0 - FRAC_PI_4);
            let m = r * r * r * (5.0 / 6.0 - FRAC_PI_4);
            let want = 16.0 * a + FRAC_PI_2 * (4.0 * a - m) + (1.0 + k) * m;
            let removed = before - b.volume(1e-10).unwrap();
            assert!(
                (removed - want).abs() < 1e-6,
                "k {k} off {off} r {r}: removed {removed}, closed form {want}"
            );
        }
    }
}

/// SolidCraft #44157, the reported block: 60 x 40 x 24, its end leaning over by 45 degrees up to
/// z = 16, a bevel 3 wide between that end and the front, and the lower front edge rounded as
/// large as the bevel. The bevel's edge along the front and the round is a line and a quarter of
/// an ellipse, which ends where the round, the bevel, the bottom and the slanted end meet. The
/// ellipse turns so far that the straight line from its middle to that end points back at its
/// other end, and the end was looked for the wrong way along it.
///
/// The volumes come from an integral made apart from the kernel, over the planes square to the
/// ball centre's path c(s): of (1 - K . q) dA ds over the part of each plane between the ball
/// and the two faces, before the end planes x = 60 and x - z = 44, with q from the centre and K
/// the path's curvature vector. c lies r inside the bevel and r inside the front, the round's
/// cylinder and the bottom in turn: a line, an ellipse and a line. Gauss-Legendre in s, in the
/// angle about c and exact in the radius, with 60, 150 and 400 steps along each part of the
/// path: 0.161209, 0.658827 and 2.74724, to a unit of the last digit given. The volumes beside
/// the larger rounds are the same integral's, with up to 2003 steps, to within 5e-6.
#[test]
fn a_bevel_s_edge_rounds_past_a_round_as_large_as_the_bevel() {
    fixes();
    let bevel = 3.0;
    let same = [(0.5, 0.161_209), (1.0, 0.658_827), (2.0, 2.747_24)];
    // a little larger than the bevel its rails end at two balls
    let larger = [(0.5, 0.161_143), (1.0, 0.658_563), (2.5, 4.378_332)];
    let largest = [(2.0, 2.439_96), (2.5, 3.894_275)];
    for (round, cases) in [
        (bevel, &same[..]),
        (bevel + 1e-6, &same),
        (bevel - 1e-6, &same),
        (1.001 * bevel, &larger),
        (1.3 * bevel, &largest),
    ] {
        for &(r, want) in cases {
            let b = make_box([0.0; 3], [60.0, 40.0, 24.0]).unwrap();
            let step = |kind: Blend, at: [f64; 3], size: f64| {
                let e = common::nearest_edge(&b, at);
                blend(&b, kind, &[e], &[size], &[], Corners::Filled).unwrap();
            };
            step(Blend::Chamfer, [60.0, 20.0, 0.0], 16.0);
            step(Blend::Chamfer, [52.0, 0.0, 8.0], bevel);
            step(Blend::Round, [18.0, 0.0, 0.0], round);
            let before = b.volume(1e-10).unwrap();
            // on the bevel's line on the front, and on the ellipse at 45 degrees
            let low = round * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
            let edges = [
                common::nearest_edge(&b, [50.0, 0.0, 6.0 + bevel * std::f64::consts::SQRT_2]),
                common::nearest_edge(
                    &b,
                    [
                        44.0 + low - (bevel - low) * std::f64::consts::SQRT_2,
                        low,
                        low,
                    ],
                ),
            ];
            blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("round {round} r {r}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "round {round} r {r}: {report}");
            let removed = before - b.volume(1e-10).unwrap();
            assert!(
                (removed - want).abs() < 2e-5,
                "round {round} r {r}: removed {removed}, integral {want}"
            );
        }
    }
}

// A tab joined to a rounded disc, with the two inside corners rounded first.
// The last round meets those rounds beyond the ends of their curved seams.
// In a radial section the ball centre is r above the tab and 5+r from
// the rim's section centre (25, 1.5). At each seam the old ball centre
// projects to x = +/-11 and lies twice as far along the same radius.
#[test]
fn tab_on_rounded_rim_blends_to_both_tangent_side_rounds() {
    use solidcore_ops::tangent_chain;
    fixes();
    let disc = make_cylinder([0.0, 0.0, -6.5], 30.0, 13.0).unwrap();
    let round = |body: &Body, pts: &[[f64; 3]], radius| {
        let picks: Vec<_> = pts.iter().map(|&p| edge_at(body, p)).collect();
        let edges = tangent_chain(body, None, &picks, &[], PI / 90.0)
            .unwrap()
            .members;
        if pts.len() == 1 {
            assert_eq!(edges.len(), 1);
        }
        blend(body, Blend::Round, &edges, &[radius], &[], Corners::Filled).unwrap();
    };
    round(&disc, &[[-30.0, 0.0, 6.5], [-30.0, 0.0, -6.5]], 5.0);
    let tab = make_box([-6.0, 27.0, -2.6], [12.0, 12.0, 5.2]).unwrap();
    let b = boolean(disc, tab, BooleanOp::Union).unwrap().unwrap();
    let y = (30.0_f64.powi(2) - 6.0_f64.powi(2)).sqrt();
    round(&b, &[[6.0, y, 0.0], [-6.0, y, 0.0]], 5.0);
    let before = b.volume(1e-9).unwrap();
    let root = 25.0 + (25.0_f64 - 1.1 * 1.1).sqrt();
    let order = b.to_record().unwrap().1;
    let (back, _) = b.copy_with_order(&order).unwrap();
    for (body, sign, r) in [(b, 1.0, 2.0), (back, -1.0, 0.2)] {
        round(&body, &[[0.0, root, sign * 2.6]], r);
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{report}");
        assert!(body.volume(1e-9).unwrap() > before);
        let record = body.to_record().unwrap().0;
        let dz = 5.0 * (1.1 + r) / (5.0 + r);
        let rho = 25.0 + (25.0 - dz * dz).sqrt();
        let x = 11.0 * rho / (2.0 * rho - 25.0);
        let y = (rho * rho - x * x).sqrt();
        for end in [-x, x] {
            assert!(
                record.vertices.iter().any(|v| {
                    let [a, b, c] = v.point;
                    (a - end).hypot(b - y).hypot(c - sign * (1.5 + dz)) <= record.tolerance
                }),
                "missing end of R{r} at x={end}"
            );
        }
    }
}

/// A stepped block whose side is a wall plane, a cylindrical strip tangent to it and a slanted
/// plane tangent to the strip (SolidCraft #24318). Names: E the end face, S the step face (the
/// edge S/E stays sharp); the side from the top down is W (the wall), the strip (split at one
/// height into U and L, or one face on the unsplit parts) and P (the slanted plane). W|U and
/// L|P are tangent lines. Chain B is the edges S/W and S/U (its end face is E), chain A the
/// edges E/L and E/P (its end face is S). The body is the union of a lower and an upper block,
/// each a YZ profile's prism cut by an XZ outline's prism; the side opposite the convex one is
/// the same profile moved 24 along -y, where the strip is a cove.
///
/// Every expected volume and vertex is the definition's, `Body ∩ Open_r(K)` (no ball of the
/// round crosses a face of the body), worked out outside the kernel: closed-form vertices, and
/// volumes by an exact section integral with an error bound of 5e-8.
mod strip_step {
    use super::*;
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_ops::{PointClass, Turn};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    #[derive(Clone, Copy)]
    pub struct Part {
        unsplit: bool,
        /// The body is read back from its record, as an application holds a body: a record
        /// keeps a straight edge's line without its ends, so the edges of the body read back
        /// are unbounded lines, where the built body's are segments.
        recorded: bool,
        /// The wall W is y = `y_w`.
        y_w: f64,
        /// The strip's axis runs along x through (`y_w - rs`, `z_c`); `rs` its radius.
        z_c: f64,
        rs: f64,
        /// P's outward normal is (0, `cos_t`, -`sin_t`).
        sin_t: f64,
        cos_t: f64,
        z_bot: f64,
        z_split: f64,
        z_top: f64,
        z_hi: f64,
        lower_xz: &'static [[f64; 2]],
        upper_xz: &'static [[f64; 2]],
        whole_xz: &'static [[f64; 2]],
        /// E is `e[0] x + e[1] z = e[2]`, S is `s[0] x + s[1] z = s[2]`; the body is below both.
        e: [f64; 3],
        s: [f64; 3],
        v0: f64,
    }

    /// The cove side is the convex one moved this far along -y.
    const SHIFT: f64 = 24.0;

    pub const OWN1: Part = Part {
        unsplit: false,
        recorded: false,
        y_w: 20.5,
        z_c: 32.5,
        rs: 6.5,
        sin_t: 5.0 / 13.0,
        cos_t: 12.0 / 13.0,
        z_bot: 6.0,
        z_split: 31.0,
        z_top: 36.0,
        z_hi: 56.0,
        lower_xz: &[[-15.0, 6.0], [15.0, 6.0], [15.0, 31.0], [-15.0, 31.0]],
        upper_xz: &[
            [-10.0, 31.0],
            [15.0, 31.0],
            [10.0, 36.0],
            [10.0, 56.0],
            [-10.0, 56.0],
        ],
        whole_xz: &[
            [-15.0, 6.0],
            [15.0, 6.0],
            [15.0, 31.0],
            [10.0, 36.0],
            [10.0, 56.0],
            [-10.0, 56.0],
            [-10.0, 31.0],
            [-15.0, 31.0],
        ],
        e: [1.0, 0.0, 15.0],
        s: [1.0, 1.0, 46.0],
        v0: 30300.0,
    };

    pub const OWN2: Part = Part {
        unsplit: false,
        recorded: false,
        y_w: 21.0,
        z_c: 30.0,
        rs: 5.0,
        sin_t: 0.6,
        cos_t: 0.8,
        z_bot: 11.0,
        z_split: 29.0,
        z_top: 35.0,
        z_hi: 50.0,
        lower_xz: &[[-16.0, 11.0], [23.5, 11.0], [16.0, 29.0], [-16.0, 29.0]],
        upper_xz: &[
            [-8.0, 29.0],
            [16.0, 29.0],
            [8.0, 35.0],
            [8.0, 50.0],
            [-8.0, 50.0],
        ],
        whole_xz: &[
            [-16.0, 11.0],
            [23.5, 11.0],
            [16.0, 29.0],
            [8.0, 35.0],
            [8.0, 50.0],
            [-8.0, 50.0],
            [-8.0, 29.0],
            [-16.0, 29.0],
        ],
        e: [12.0, 5.0, 337.0],
        s: [3.0, 4.0, 164.0],
        v0: 24084.0,
    };

    /// [`OWN1`] and [`OWN2`] with the strip as one face.
    pub const OWN1U: Part = Part {
        unsplit: true,
        ..OWN1
    };
    pub const OWN2U: Part = Part {
        unsplit: true,
        ..OWN2
    };
    /// [`OWN1`] read back from its record.
    pub const OWN1R: Part = Part {
        recorded: true,
        ..OWN1
    };

    impl Part {
        fn yc(&self) -> f64 {
            self.y_w - self.rs
        }
        /// The strip's angle at its tangent line with P (the wall's is 0).
        fn a_t(&self) -> f64 {
            det::atan2(-self.sin_t, self.cos_t)
        }
        fn a_split(&self) -> f64 {
            det::asin((self.z_split - self.z_c) / self.rs)
        }
        fn on_arc(&self, a: f64) -> [f64; 2] {
            [
                self.yc() + self.rs * det::cos(a),
                self.z_c + self.rs * det::sin(a),
            ]
        }
        /// The tangent line L|P in (y, z).
        fn t(&self) -> [f64; 2] {
            self.on_arc(self.a_t())
        }
        fn p_y(&self, z: f64) -> f64 {
            let t = self.t();
            t[0] - (t[1] - z) * self.sin_t / self.cos_t
        }
        fn strip_y(&self, z: f64) -> f64 {
            self.yc() + (self.rs * self.rs - (z - self.z_c) * (z - self.z_c)).sqrt()
        }
        fn x_on(plane: [f64; 3], z: f64) -> f64 {
            (plane[2] - plane[1] * z) / plane[0]
        }
        /// A point of each edge on the convex side: S/W, S/U, E/L, E/P.
        fn picks(&self) -> [[f64; 3]; 4] {
            let z_sw = 0.5 * (self.z_c + self.z_top);
            let z_su = 0.5 * (self.z_split + self.z_c);
            let z_el = 0.5 * (self.t()[1] + self.z_split);
            let z_ep = 0.5 * (self.z_bot + self.t()[1]);
            [
                [Self::x_on(self.s, z_sw), self.y_w, z_sw],
                [Self::x_on(self.s, z_su), self.strip_y(z_su), z_su],
                [Self::x_on(self.e, z_el), self.strip_y(z_el), z_el],
                [Self::x_on(self.e, z_ep), self.p_y(z_ep), z_ep],
            ]
        }

        /// The YZ profile between the heights of angles `from` and `to` on the strip (the
        /// bottom when `from` is `None`, the top when `to` is `None`), and its copy on the
        /// cove side.
        fn section(&self, from: Option<f64>, to: Option<f64>) -> Region2 {
            let v = Vec2::new;
            let (yc, zc) = (self.yc(), self.z_c);
            let t = self.t();
            let a_t = self.a_t();
            let mut right = vec![];
            let start = match from {
                None => {
                    let yb = self.p_y(self.z_bot);
                    right.push(Seg2::Line {
                        a: v(yb - SHIFT, self.z_bot),
                        b: v(yb, self.z_bot),
                    });
                    right.push(Seg2::Line {
                        a: v(yb, self.z_bot),
                        b: v(t[0], t[1]),
                    });
                    a_t
                }
                Some(a) => {
                    let s = self.on_arc(a);
                    right.push(Seg2::Line {
                        a: v(s[0] - SHIFT, s[1]),
                        b: v(s[0], s[1]),
                    });
                    a
                }
            };
            let end = to.unwrap_or(0.0);
            right.push(Seg2::Arc {
                center: v(yc, zc),
                radius: self.rs,
                start,
                sweep: end - start,
            });
            match to {
                None => {
                    right.push(Seg2::Line {
                        a: v(self.y_w, zc),
                        b: v(self.y_w, self.z_hi),
                    });
                    right.push(Seg2::Line {
                        a: v(self.y_w, self.z_hi),
                        b: v(self.y_w - SHIFT, self.z_hi),
                    });
                    right.push(Seg2::Line {
                        a: v(self.y_w - SHIFT, self.z_hi),
                        b: v(self.y_w - SHIFT, zc),
                    });
                }
                Some(a) => {
                    let s = self.on_arc(a);
                    right.push(Seg2::Line {
                        a: v(s[0], s[1]),
                        b: v(s[0] - SHIFT, s[1]),
                    });
                }
            }
            right.push(Seg2::Arc {
                center: v(yc - SHIFT, zc),
                radius: self.rs,
                start: end,
                sweep: start - end,
            });
            if from.is_none() {
                let yb = self.p_y(self.z_bot);
                right.push(Seg2::Line {
                    a: v(t[0] - SHIFT, t[1]),
                    b: v(yb - SHIFT, self.z_bot),
                });
            }
            Region2 {
                outer: Loop2 { segs: right },
                holes: vec![],
            }
        }

        /// The body, 16 faces (14 unsplit), 38 edges (36), 24 vertices, volume `v0`.
        pub fn build(&self) -> Body {
            let made = self.made();
            if !self.recorded {
                return made;
            }
            let (record, _) = made.to_record().unwrap();
            Body::from_record(&record, true).unwrap().0
        }

        fn made(&self) -> Body {
            let yz = |region: Region2| {
                extrude_planar_regions(&Plane::YZ, &[region], -60.0, 60.0).unwrap()
            };
            let cut = |profile: Body, outline: &[[f64; 2]]| {
                boolean(profile, xz_prism(outline), BooleanOp::Intersect)
                    .unwrap()
                    .unwrap()
            };
            if self.unsplit {
                return cut(yz(self.section(None, None)), self.whole_xz);
            }
            let split = self.a_split();
            let lower = cut(yz(self.section(None, Some(split))), self.lower_xz);
            let upper = cut(yz(self.section(Some(split), None)), self.upper_xz);
            boolean(lower, upper, BooleanOp::Union).unwrap().unwrap()
        }
    }

    /// The outline in (x, z) as a prism along y (`Plane::XZ` maps sketch (u, v) to (x, -z)).
    fn xz_prism(outline: &[[f64; 2]]) -> Body {
        let mut points: Vec<Vec2> = outline.iter().map(|q| Vec2::new(q[0], -q[1])).collect();
        let n = points.len();
        let area: f64 = (0..n)
            .map(|i| {
                let (a, b) = (points[i], points[(i + 1) % n]);
                a.x * b.y - b.x * a.y
            })
            .sum();
        if area < 0.0 {
            points.reverse();
        }
        let region = Region2 {
            outer: Loop2::polygon(&points),
            holes: vec![],
        };
        extrude_planar_regions(&Plane::XZ, &[region], -60.0, 60.0).unwrap()
    }

    /// Which side of the part the picked edges are on.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Side {
        /// The +y side, the strip convex.
        Convex,
        /// The -y side, the strip a cove.
        Cove,
        /// The convex side of the part reflected in y = 0.
        Mirror,
    }

    /// Chain B: the picks S/W and S/U.
    pub const B: u8 = 0b0011;
    /// Chain A: the picks E/L and E/P.
    pub const A: u8 = 0b1100;
    /// Both chains.
    pub const ALL: u8 = 0b1111;
    /// The picks in their own order.
    pub const ORDER: [usize; 4] = [0, 1, 2, 3];

    /// A point of the part's convex side as it lies on `side`.
    fn on_side(side: Side, q: [f64; 3]) -> [f64; 3] {
        match side {
            Side::Convex => q,
            Side::Cove => [q[0], q[1] - SHIFT, q[2]],
            Side::Mirror => [q[0], -q[1], q[2]],
        }
    }

    /// The part with `side` in place (reflected for [`Side::Mirror`]).
    pub fn body(part: &Part, side: Side) -> Body {
        let b = part.build();
        if side == Side::Mirror {
            let m = solidcore_ops::affine::reflection([0.0; 3], [0.0, 1.0, 0.0]).unwrap();
            b.transform(&m).unwrap();
        }
        b
    }

    /// The part's picks of `mask` on `side`, in `order`, rounded `r`.
    pub fn round(
        part: &Part,
        side: Side,
        mask: u8,
        order: [usize; 4],
        turn: Option<Turn>,
        r: f64,
    ) -> Result<Body, Error> {
        fixes();
        let b = body(part, side);
        let picks = part.picks();
        let edges: Vec<usize> = order
            .iter()
            .filter(|&&i| mask & (1 << i) != 0)
            .map(|&i| edge_at(&b, on_side(side, picks[i])))
            .collect();
        let sizes = vec![r; edges.len()];
        match turn {
            None => blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)?,
            Some(turn) => blend_with(
                &b,
                Blend::Round,
                &edges,
                &sizes,
                &[],
                Corners::Filled,
                BlendOptions {
                    turn,
                    ..BlendOptions::default()
                },
            )?,
        };
        Ok(b)
    }

    /// `made` is valid at every check level, has the definition's `volume` within `tolerance`
    /// and a vertex within 1e-9 of each of `vertices` (given on the convex side or, for the
    /// cove, as they are).
    pub fn assert_definition(
        what: &str,
        made: &Body,
        side: Side,
        volume: f64,
        tolerance: f64,
        vertices: &[[f64; 3]],
    ) {
        assert!(
            made.check(CheckLevel::All).unwrap().is_valid(),
            "{what}: not valid"
        );
        let got = made.volume(1e-12).unwrap();
        assert!(
            (got - volume).abs() <= tolerance,
            "{what}: volume {got}, the definition's {volume} (off by {:e})",
            got - volume
        );
        for &v in vertices {
            let want = if side == Side::Mirror {
                on_side(side, v)
            } else {
                v
            };
            let d = nearest_vertex(made, want);
            assert!(d <= 1e-9, "{what}: no vertex at {want:?} (nearest {d:e})");
        }
    }

    /// The parts of the side, as [`no_gouge`] names the one a ball touches.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Support {
        Wall,
        Strip,
        Slant,
    }

    /// The distance from (y, z) on the convex side to each part of the side **as a set**: W
    /// the half-plane above its tangent line with the strip, the strip its cylinder inside its
    /// sector, P the half-plane below its tangent line; a point past a part's extent measures
    /// to that part's boundary line.
    fn side_distances(part: &Part, y: f64, z: f64) -> [(Support, f64); 3] {
        let (yc, zc) = (part.yc(), part.z_c);
        let wall = det::hypot(y - part.y_w, z - z.max(zc));
        let angle = det::atan2(z - zc, y - yc).clamp(part.a_t(), 0.0);
        let on = part.on_arc(angle);
        let strip = det::hypot(y - on[0], z - on[1]);
        let t = part.t();
        // down P from the tangent line
        let along = [-part.sin_t, -part.cos_t];
        let s = ((y - t[0]) * along[0] + (z - t[1]) * along[1]).max(0.0);
        let slant = det::hypot(y - t[0] - s * along[0], z - t[1] - s * along[1]);
        [
            (Support::Wall, wall),
            (Support::Strip, strip),
            (Support::Slant, slant),
        ]
    }

    /// The no-gouge test of the round of `chain` ([`B`], [`A`] or [`ALL`]) of radius `r` on
    /// `made`, without a mesh. A face of `made` is a face of the round when a point inside it is off
    /// the unblended body's boundary. At each sampled point `p` of such a face, with the
    /// surface's unit normal `n`, the ball's centre is `c = p ± r n` (the sign that puts it on
    /// the chain plane's offset), and:
    /// 1. `c` is `r` under the chain's plane (S for chain B, E for chain A, either of them for
    ///    both chains), within 1e-9;
    /// 2. `c` is at least `r - 1e-9` from the side as a set ([`side_distances`]);
    /// 3. it is at `r` from one part of the side inside the face, the same part all over the
    ///    face (the face's support), and from at most two anywhere;
    /// 4. `p` is not outside the unblended body.
    ///
    /// The samples: 9 points along every edge of the face and a 9 x 9 grid of the box of
    /// their parameters on the surface (grid points outside the face skipped). Necessary, not
    /// sufficient: always beside the vertices and the volume. Returns the supports of the
    /// round's faces, sorted.
    pub fn no_gouge(
        what: &str,
        part: &Part,
        side: Side,
        chain: u8,
        r: f64,
        made: &Body,
    ) -> Vec<Support> {
        let mut supports: Vec<Support> = round_faces(what, part, side, chain, r, made)
            .into_iter()
            .map(|(_, support)| support)
            .collect();
        supports.sort();
        supports
    }

    /// [`no_gouge`]'s test, returning each face of the round by its index in `made`'s face
    /// list (the order the blend's made faces are given in) with its support.
    pub fn round_faces(
        what: &str,
        part: &Part,
        side: Side,
        chain: u8,
        r: f64,
        made: &Body,
    ) -> Vec<(usize, Support)> {
        use solidcore::nurbs::knots::Side as KnotSide;
        use solidcore::query::api_queries::surface_closest_point;
        use solidcore::query::face::p1::point_on_face;
        use solidcore::topology::{edge, face::p2 as face};
        const TOL: f64 = 1e-9;
        let input = body(part, side);
        let within = made.tolerance().unwrap();
        let (k, mut b) = common::kernel_copy(made);
        let planes: &[[f64; 3]] = match chain {
            B => &[part.s],
            A => &[part.e],
            _ => &[part.s, part.e],
        };
        let convex = |p: solidcore::Vec3| match side {
            Side::Convex => (p.y, p.z),
            Side::Cove => (p.y + SHIFT, p.z),
            Side::Mirror => (-p.y, p.z),
        };
        let mut supports = vec![];
        let faces: Vec<_> = b.face_list().to_vec();
        let edges: Vec<_> = b.edge_list().to_vec();
        for (index, f) in faces.into_iter().enumerate() {
            let surface = face::surface(&b, f).unwrap().unwrap().clone();
            let mut rim = vec![];
            for &e in &edges {
                if !edge::faces(&b, e, None).unwrap().contains(&f) {
                    continue;
                }
                let record = b.edge(e).unwrap();
                let (curve, ivl) = (record.curve.as_ref().unwrap(), record.interval);
                for i in 0..9 {
                    let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 8.0;
                    rim.push(curve.evaluate_point(&k, t).unwrap());
                }
            }
            let uvs: Vec<_> = rim
                .iter()
                .map(|&p| surface_closest_point(&k, &surface, p).unwrap().uvs[0])
                .collect();
            let low = uvs
                .iter()
                .fold([f64::INFINITY; 2], |m, uv| [m[0].min(uv.x), m[1].min(uv.y)]);
            let high = uvs.iter().fold([f64::NEG_INFINITY; 2], |m, uv| {
                [m[0].max(uv.x), m[1].max(uv.y)]
            });
            let mut inside = vec![];
            for i in 1..=9 {
                for j in 1..=9 {
                    let uv = solidcore::Vec2::new(
                        low[0] + (high[0] - low[0]) * f64::from(i) / 10.0,
                        low[1] + (high[1] - low[1]) * f64::from(j) / 10.0,
                    );
                    let p = surface.evaluate_point(&k, uv).unwrap();
                    if point_on_face(&k, &mut b, f, p, 1e-7).unwrap().is_some() {
                        inside.push(p);
                    }
                }
            }
            let Some(&first) = inside.first() else {
                continue;
            };
            let class = |p: solidcore::Vec3| input.classify_point([p.x, p.y, p.z]).unwrap();
            if class(first) == PointClass::OnBoundary {
                continue;
            }
            // a face of the round
            let mut support = None;
            let interior = inside.len();
            for (at, &p) in inside.iter().chain(&rim).enumerate() {
                assert!(
                    class(p) != PointClass::Outside,
                    "{what}: {p:?} of the round is outside the unblended body"
                );
                // on the surface: an edge's curve is the surface's only within the body's
                // tolerance
                let uv = surface_closest_point(&k, &surface, p).unwrap().uvs[0];
                let off = surface.evaluate_point(&k, uv).unwrap().distance(p);
                assert!(off <= within, "{what}: {p:?} is {off:e} off its face");
                let p = surface.evaluate_point(&k, uv).unwrap();
                let n = surface
                    .evaluate_normal(&k, uv, KnotSide::Left, KnotSide::Left)
                    .unwrap();
                let under = |c: solidcore::Vec3| {
                    planes
                        .iter()
                        .map(|plane| {
                            let norm = det::hypot(plane[0], plane[1]);
                            ((plane[0] * c.x + plane[1] * c.z - plane[2]) / norm + r).abs()
                        })
                        .fold(f64::INFINITY, f64::min)
                };
                let (c0, c1) = (p - n * r, p + n * r);
                let c = if under(c0) <= under(c1) { c0 } else { c1 };
                assert!(
                    under(c) <= TOL,
                    "{what}: the ball at {p:?} is {:e} off the chain plane's offset",
                    under(c)
                );
                let (y, z) = convex(c);
                let distances = side_distances(part, y, z);
                let touched: Vec<Support> = distances
                    .iter()
                    .filter(|(_, d)| (d - r).abs() <= TOL)
                    .map(|(s, _)| *s)
                    .collect();
                for (s, d) in distances {
                    assert!(
                        d >= r - TOL,
                        "{what}: the ball at {p:?} crosses {s:?} by {:e}",
                        r - d
                    );
                }
                assert!(
                    !touched.is_empty() && touched.len() <= 2,
                    "{what}: the ball at {p:?} touches {touched:?} of {distances:?}"
                );
                if at < interior {
                    assert!(
                        touched.len() == 1,
                        "{what}: the ball at {p:?} inside a face touches {touched:?}"
                    );
                    assert!(
                        support.is_none() || support == Some(touched[0]),
                        "{what}: one face of the round on {support:?} and {touched:?}"
                    );
                    support = Some(touched[0]);
                }
            }
            supports.extend(support.map(|support| (index, support)));
        }
        supports
    }

    /// A second value of the definition's volume for own1 with chain A alone below its event
    /// (r < 1.5), worked out another way than the other expected values: the body less the set
    /// of its points no ball reaches, `(x - (15 - r))^2 + (r - t)^2 >= r^2` with `t` the depth
    /// under the side, integrated in closed form across the strip and the slant and by Gauss's
    /// rule along the ball's angle.
    fn own1_chain_a_alone(r: f64) -> f64 {
        const NODES: [(f64, f64); 5] = [
            (0.0, 0.568_888_888_888_888_9),
            (-0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
            (0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
            (-0.906_179_845_938_664, 0.236_926_885_056_189_08),
            (0.906_179_845_938_664, 0.236_926_885_056_189_08),
        ];
        let (rs, a_t) = (OWN1.rs, OWN1.a_t());
        let strip = |th: f64| {
            let (t, c) = (r * (1.0 - det::cos(th)), r - r * det::sin(th));
            let rho = rs - t;
            let split = det::asin((OWN1.z_split - OWN1.z_c) / rho);
            let k = (r - 1.5) - r * det::sin(th);
            let top = det::asin(k / rho);
            let v = c * rho * (split - a_t)
                + rho * (k * (top - split) + rho * (det::cos(top) - det::cos(split)));
            v * r * det::sin(th)
        };
        let slant = |th: f64| {
            let (t, c) = (r * (1.0 - det::cos(th)), r - r * det::sin(th));
            c * (13.0 / 12.0) * (24.0 + 5.0 * t / 13.0) * r * det::sin(th)
        };
        let pieces = 64_u32;
        let width = std::f64::consts::FRAC_PI_2 / f64::from(pieces);
        let mut removed = 0.0;
        for i in 0..pieces {
            let mid = (f64::from(i) + 0.5) * width;
            for (x, w) in NODES {
                let th = mid + 0.5 * width * x;
                removed += w * (strip(th) + slant(th)) * 0.5 * width;
            }
        }
        OWN1.v0 - removed
    }

    /// One control: a radius below the chain's event, which main builds as the definition.
    fn control(what: &str, part: &Part, side: Side, mask: u8, r: f64, volume: f64) -> Body {
        let made = round(part, side, mask, ORDER, None, r).unwrap();
        assert_definition(what, &made, side, volume, 1e-5, &[]);
        made
    }

    /// The parts are what the expected values were worked out on: their volumes and counts.
    #[test]
    fn the_strip_step_parts_have_their_volumes_and_counts() {
        fixes();
        for (part, counts) in [
            (&OWN1, [16, 38, 24]),
            (&OWN2, [16, 38, 24]),
            (&OWN1U, [14, 36, 24]),
            (&OWN2U, [14, 36, 24]),
            (&OWN1R, [16, 38, 24]),
        ] {
            let b = part.build();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            assert!((b.volume(1e-12).unwrap() - part.v0).abs() <= 1e-8);
            assert_eq!(b.counts().unwrap(), counts);
        }
    }

    /// Below its event (the radius at which the side rail's end on the end face reaches the
    /// smooth edge) a single chain's round ends before the smooth edge, and the build is the
    /// definition's body: volume within 1e-5, the end vertices where the closed forms put
    /// them, no ball across the side.
    #[test]
    fn a_round_ending_before_the_smooth_edge_is_the_definition_s() {
        let made = control(
            "own1 B 0.4",
            &OWN1,
            Side::Convex,
            B,
            0.4,
            30299.732815758973,
        );
        assert_definition(
            "own1 B 0.4",
            &made,
            Side::Convex,
            30299.732815758973,
            1e-5,
            &[
                [15.0, 19.83364996058, 31.0],
                [15.0, 20.115961231851, 30.298859793087],
            ],
        );
        let made = control(
            "own1 B 0.5",
            &OWN1,
            Side::Convex,
            B,
            0.5,
            30299.578513034678,
        );
        assert_definition(
            "own1 B 0.5",
            &made,
            Side::Convex,
            30299.578513034678,
            1e-5,
            &[
                [15.0, 19.706517311655, 31.0],
                [15.0, 20.044250517559, 30.108967653715],
            ],
        );
        assert_eq!(
            no_gouge("own1 B 0.5", &OWN1, Side::Convex, B, 0.5, &made),
            [Support::Wall, Support::Strip]
        );
        control("own1 A 1.0", &OWN1, Side::Convex, A, 1.0, 30294.14465686143);
        for (r, volume) in [(1.0, 30294.14465686143), (1.4, 30288.484719383185)] {
            let closed = own1_chain_a_alone(r);
            assert!((closed - volume).abs() <= 1e-9, "own1 A {r}: {closed}");
        }
        let made = control(
            "own1 A 1.4",
            &OWN1,
            Side::Convex,
            A,
            1.4,
            30288.484719383185,
        );
        assert_definition(
            "own1 A 1.4",
            &made,
            Side::Convex,
            30288.484719383185,
            1e-5,
            &[[13.6, 20.499230723709, 32.4]],
        );
        assert_eq!(
            no_gouge("own1 A 1.4", &OWN1, Side::Convex, A, 1.4, &made),
            [Support::Strip, Support::Slant]
        );
        control(
            "own2 B 0.5",
            &OWN2,
            Side::Convex,
            B,
            0.5,
            24083.410558250784,
        );
        control("own2 A 0.8", &OWN2, Side::Convex, A, 0.8, 24078.57391983099);
        control(
            "own1 cove B 0.9",
            &OWN1,
            Side::Cove,
            B,
            0.9,
            30298.88399340066,
        );
        control(
            "own1 cove A 1.0",
            &OWN1,
            Side::Cove,
            A,
            1.0,
            30294.146431210425,
        );
    }

    /// Both chains together below every event: the corner at the vertex where they meet is
    /// main's, and the volumes are the definition's within 1e-6.
    #[test]
    fn both_chains_rounded_below_their_events_are_the_definition_s() {
        let made = round(&OWN1, Side::Convex, ALL, ORDER, None, 0.8).unwrap();
        assert_definition(
            "own1 four edges 0.8",
            &made,
            Side::Convex,
            30295.24997736387,
            1e-6,
            &[],
        );
        let made = round(&OWN2, Side::Convex, ALL, ORDER, None, 1.0).unwrap();
        assert_definition(
            "own2 four edges 1.0",
            &made,
            Side::Convex,
            24073.308147859436,
            1e-6,
            &[],
        );
    }

    /// One radius of chain B past its event with the end face clear of every ball section at a
    /// smooth edge: the definition's volume and vertices (the rail ends Q on S/E and R on the
    /// end face's edge with P, then the feet of the ball section at L|P).
    struct PastTheEdge {
        what: &'static str,
        r: f64,
        volume: f64,
        vertices: &'static [[f64; 3]],
    }

    const OWN1_B: [PastTheEdge; 2] = [
        PastTheEdge {
            what: "own1 B 1.0",
            r: 1.0,
            volume: 30298.21569809753,
            vertices: &[
                [15.0, 19.038705507839, 31.0],
                [15.0, 19.667154605421, 29.201171053012],
                [14.201171053012, 20.0, 30.0],
                [14.908277834198, 19.076923076923, 31.091722165802],
            ],
        },
        PastTheEdge {
            what: "own1 B 2.0",
            r: 2.0,
            volume: 30291.951511616862,
            // Q, R, the feet at W|U, the feet at L|P, the far end
            vertices: &[
                [15.0, 17.66074434901121, 31.0],
                [15.0, 18.917642544176267, 27.402342106023042],
                [10.67157287525381, 20.5, 32.5],
                [12.085786437626904, 18.5, 33.91421356237309],
                [12.40234210602304, 20.0, 30.0],
                [13.816555668396136, 18.153846153846153, 32.183444331603866],
                [10.0, 18.5, 36.0],
                [10.0, 20.5, 33.17157287525381],
            ],
        },
    ];

    const OWN2_B: [PastTheEdge; 2] = [
        PastTheEdge {
            what: "own2 B 1.5",
            r: 1.5,
            volume: 24077.251231077676,
            vertices: &[
                [16.0, 18.725, 29.0],
                [17.681818181818, 18.472727272727, 24.963636363636],
            ],
        },
        PastTheEdge {
            what: "own2 B 2.5",
            r: 2.5,
            volume: 24059.447367335586,
            vertices: &[
                [16.0, 16.875, 29.0],
                [18.80303030303, 16.454545454545, 22.272727272727],
            ],
        },
    ];

    /// `case` on `part` and `side`: the definition's body, the round one face a pair of faces
    /// its balls touch (`supports`).
    fn assert_past_the_edge(
        part: &Part,
        side: Side,
        order: [usize; 4],
        turn: Option<Turn>,
        case: &PastTheEdge,
        supports: &[Support],
    ) {
        let what = format!("{} {side:?} {order:?} {turn:?}", case.what);
        let made =
            round(part, side, B, order, turn, case.r).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_definition(&what, &made, side, case.volume, 1e-5, case.vertices);
        let found = no_gouge(&what, part, side, B, case.r, &made);
        assert!(on_supports(&found, supports), "{what}: {found:?}");
    }

    const SPLIT: [Support; 4] = [
        Support::Wall,
        Support::Strip,
        Support::Strip,
        Support::Slant,
    ];
    const UNSPLIT: [Support; 3] = [Support::Wall, Support::Strip, Support::Slant];

    /// Whether `made` is the round on `supports`. The strip's two faces U and L are one cylinder,
    /// so the ball that rolls on S over both runs on one torus: its pieces over U and over L lie
    /// on the same surface, and the blend may give them as one face or as two (since
    /// solidcraft#35230 one, by the order of the picks). The body is the same.
    fn on_supports(made: &[Support], supports: &[Support]) -> bool {
        made == supports || (supports == SPLIT.as_slice() && made == UNSPLIT.as_slice())
    }

    /// #24318, part 1. Past the chain's event the side rail of the round of S/U crosses the
    /// smooth edge L|P onto the slanted plane before the round's end on E. The round is built
    /// on the faces its balls touch: a cylinder on S and W, the canal on S and the strip (one
    /// face over U, one over L), and a cylinder on S and P that E cuts from Q to R. Before:
    /// `BlendFailed { class: TrimLeaks, status: 1001 }` (own2 at 2.5:
    /// `corner_edges_not_computed`).
    #[test]
    fn a_round_whose_rail_crosses_a_smooth_edge_onto_a_plane_before_its_end_is_built_on_the_plane()
    {
        for case in &OWN1_B {
            assert_past_the_edge(&OWN1, Side::Convex, ORDER, None, case, &SPLIT);
        }
        for case in &OWN2_B {
            assert_past_the_edge(&OWN2, Side::Convex, ORDER, None, case, &SPLIT);
        }
    }

    /// The same with the strip held as one face: the same bodies. Before: refused as too
    /// large, naming the event radius, or a raw `corner_edges_not_computed`.
    #[test]
    fn a_round_past_a_smooth_edge_of_a_one_face_strip_is_the_same_body() {
        for case in &OWN1_B {
            assert_past_the_edge(&OWN1U, Side::Convex, ORDER, None, case, &UNSPLIT);
        }
        for case in &OWN2_B {
            assert_past_the_edge(&OWN2U, Side::Convex, ORDER, None, case, &UNSPLIT);
        }
    }

    /// The mirrored part, the picks in another order and each way of turning give the same
    /// body (mirrored).
    #[test]
    fn a_round_past_a_smooth_edge_is_the_same_mirrored_in_any_pick_order_and_turn() {
        for case in &OWN1_B {
            assert_past_the_edge(&OWN1, Side::Mirror, ORDER, None, case, &SPLIT);
            assert_past_the_edge(&OWN1, Side::Convex, [1, 0, 3, 2], None, case, &SPLIT);
            for turn in [Turn::Mitre, Turn::MitreFirst] {
                assert_past_the_edge(&OWN1, Side::Convex, ORDER, Some(turn), case, &SPLIT);
            }
        }
    }

    /// A chain's round at a radius where the end face crosses the ball section at a smooth edge
    /// once: the definition's volume and vertices (Q and R the rail ends, K where the end face
    /// crosses the section, then the section's feet on the side).
    struct Crossed {
        what: &'static str,
        chain: u8,
        r: f64,
        volume: f64,
        vertices: &'static [[f64; 3]],
    }

    const OWN1_CROSSED: [Crossed; 4] = [
        Crossed {
            what: "own1 B 0.7",
            chain: B,
            r: 0.7,
            volume: 30299.156201541897,
            vertices: &[
                [15.0, 19.446106477063065, 31.0],
                [15.0, 19.892008223795028, 29.740819737108065],
                [15.0, 20.003991050431896, 30.25751732521198],
                [12.510050506338834, 20.5, 32.5],
                [14.740819737108064, 20.0, 30.0],
            ],
        },
        Crossed {
            what: "own1 B 0.9",
            chain: B,
            r: 0.9,
            volume: 30298.572154773134,
            vertices: &[
                [15.0, 19.1764671051593, 31.0],
                [15.0, 19.742105811545986, 29.381053947710367],
                [15.0, 19.6815805748807, 30.751620812756006],
                [12.227207793864215, 20.5, 32.5],
                [14.381053947710368, 20.0, 30.0],
            ],
        },
        Crossed {
            what: "own1 A 1.6",
            chain: A,
            r: 1.6,
            volume: 30284.93434547758,
            vertices: &[
                [15.0, 18.66476151587624, 31.0],
                [13.4, 20.5, 32.6],
                [13.5, 20.49687194226713, 32.5],
                [13.4, 20.5, 32.5],
                [13.4, 20.0, 30.0],
                [15.0, 18.523076923076925, 30.615384615384617],
            ],
        },
        Crossed {
            what: "own1 A 2.0",
            chain: A,
            r: 2.0,
            volume: 30276.3810355208,
            vertices: &[
                [15.0, 18.242640687119284, 31.0],
                [13.0, 20.5, 33.0],
                [13.5, 20.43649167310371, 32.5],
                [13.0, 20.5, 32.5],
                [13.0, 20.0, 30.0],
                [15.0, 18.153846153846153, 30.76923076923077],
            ],
        },
    ];

    const OWN2_CROSSED: [Crossed; 5] = [
        Crossed {
            what: "own2 B 0.8",
            chain: B,
            r: 0.8,
            volume: 24082.40655019623,
            vertices: &[
                [16.0, 19.866574711550264, 29.0],
                [16.8969696969697, 19.885454545454547, 26.847272727272728],
                [16.79408893026985, 20.053538971417332, 27.09418656735236],
                [13.333333333333334, 21.0, 30.0],
                [16.69333333333333, 20.0, 27.0],
            ],
        },
        Crossed {
            what: "own2 B 1.4",
            chain: B,
            r: 1.4,
            volume: 24078.28848884482,
            vertices: &[
                [16.0, 18.909570415026934, 29.0],
                [17.56969696969697, 18.674545454545456, 25.232727272727274],
                [16.168458640608133, 19.570401529545663, 28.595699262540485],
                [12.333333333333334, 21.0, 30.0],
                [15.213333333333333, 20.0, 27.0],
            ],
        },
        Crossed {
            what: "own2 A 0.9",
            chain: A,
            r: 0.9,
            volume: 24077.123307221802,
            vertices: &[
                [16.0, 19.8727083317086, 29.0],
                [14.581818181818182, 21.0, 30.063636363636363],
                [14.645833333333334, 20.999082648800986, 30.015625],
                [14.608333333333333, 21.0, 30.0],
                [15.633333333333333, 20.0, 27.0],
                [16.464102564102564, 19.28, 27.886153846153846],
            ],
        },
        Crossed {
            what: "own2 A 1.5",
            chain: A,
            r: 1.5,
            volume: 24064.746744543474,
            vertices: &[
                [16.0, 19.124630155629216, 29.0],
                [13.636363636363637, 21.0, 30.772727272727273],
                [14.413690476190476, 20.916563301238536, 30.189732142857142],
                [13.958333333333334, 21.0, 30.0],
                [14.833333333333334, 20.0, 27.0],
                [16.21794871794872, 18.8, 28.476923076923075],
            ],
        },
        Crossed {
            what: "own2 A 2.0",
            chain: A,
            r: 2.0,
            volume: 24049.554294968406,
            vertices: &[
                [16.0, 18.422771653542096, 29.0],
                [12.848484848484848, 21.0, 31.363636363636363],
                [14.220238095238095, 20.8006020021518, 30.334821428571427],
                [13.416666666666666, 21.0, 30.0],
                [14.166666666666666, 20.0, 27.0],
                [16.012820512820515, 18.4, 28.96923076923077],
            ],
        },
    ];

    /// `case` on `part` and `side`: the definition's body, each face of the round on the part
    /// of the side its balls touch (`supports`).
    fn assert_crossed(
        part: &Part,
        side: Side,
        order: [usize; 4],
        turn: Option<Turn>,
        case: &Crossed,
        supports: &[Support],
    ) {
        let what = format!("{} {side:?} {order:?} {turn:?}", case.what);
        let made = round(part, side, case.chain, order, turn, case.r)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_definition(&what, &made, side, case.volume, 1e-5, case.vertices);
        let found = no_gouge(&what, part, side, case.chain, case.r, &made);
        assert!(on_supports(&found, supports), "{what}: {found:?}");
    }

    /// The end face crosses the ball section at a smooth edge of the side once: the round
    /// leaves the side's face before its end, and the end face cuts the piece before the edge
    /// from its rail on the chain's plane to the section, and the piece past it from there to
    /// the side. Chain B (the step's edges) between its first two events, where the end face E
    /// cuts the canal on the strip and the cylinder on the slanted plane; chain A (the end
    /// face's edges) past its event, where the step S cuts the torus on the strip and the
    /// cylinder on the wall. Each is the definition's body, no ball across the side. Before:
    /// `BlendFailed { class: TrimLeaks, status: 1001 }`.
    #[test]
    fn a_round_whose_end_face_crosses_a_ball_section_at_a_smooth_edge_is_cut_on_both_pieces() {
        for case in &OWN1_CROSSED {
            assert_crossed(&OWN1, Side::Convex, ORDER, None, case, &SPLIT);
        }
        for case in &OWN2_CROSSED {
            assert_crossed(&OWN2, Side::Convex, ORDER, None, case, &SPLIT);
        }
    }

    /// The same with the strip held as one face: the same bodies. Before: refused as too
    /// large, or `BlendFailed { class: TrimLeaks }`.
    #[test]
    fn a_round_whose_end_face_crosses_a_ball_section_of_a_one_face_strip_is_the_same_body() {
        for case in &OWN1_CROSSED {
            assert_crossed(&OWN1U, Side::Convex, ORDER, None, case, &UNSPLIT);
        }
        for case in &OWN2_CROSSED {
            assert_crossed(&OWN2U, Side::Convex, ORDER, None, case, &UNSPLIT);
        }
    }

    /// The same on the part read back from its record, as an application holds a body: its
    /// straight edges are unbounded lines, whose own start is 1e7 lengths outside the body.
    /// The end of the rail on the end face is the root of such an edge's line with the
    /// strip's offset cylinder, worked out from a point on the edge: the same bodies, the
    /// cove's and the two chains' together with them. From the line's start the root was up
    /// to 1e-2 off the rail, and the round was not built (`BlendFailed { status: 1001,
    /// "Fillet Surface Computation Failure" }`).
    #[test]
    fn a_round_whose_end_face_crosses_a_ball_section_is_the_same_on_a_body_read_from_its_record() {
        for case in &OWN1_CROSSED {
            assert_crossed(&OWN1R, Side::Convex, ORDER, None, case, &SPLIT);
        }
        for (what, chain, volume) in [
            ("own1r cove A 2.0", A, 30276.39566265803),
            ("own1r cove B 2.0", B, 30294.85218791466),
        ] {
            let made = round(&OWN1R, Side::Cove, chain, ORDER, None, 2.0)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_definition(what, &made, Side::Cove, volume, 1e-5, &[]);
        }
        for case in &OWN1_ALL {
            assert_past_the_joint(&OWN1R, Side::Convex, ORDER, None, case);
        }
    }

    /// The mirrored part, the picks in another order and each way of turning give the same
    /// body (mirrored).
    #[test]
    fn a_round_whose_end_face_crosses_a_ball_section_is_the_same_mirrored_in_any_order_and_turn() {
        for case in &OWN1_CROSSED {
            assert_crossed(&OWN1, Side::Mirror, ORDER, None, case, &SPLIT);
            assert_crossed(&OWN1, Side::Convex, [1, 0, 3, 2], None, case, &SPLIT);
            for turn in [Turn::Mitre, Turn::MitreFirst] {
                assert_crossed(&OWN1, Side::Convex, ORDER, Some(turn), case, &SPLIT);
            }
        }
    }

    /// On the cove side (the strip concave) a round past its event was built on the strip's
    /// cylinder carried past its tangent line with the next face, where the strip is not: a
    /// valid body that was not the definition's (own1 chain A at 2: 30276.39582829034, 1.7e-4
    /// too much; chain B at 2: 30294.86004031358, 7.9e-3 too much; both values are the
    /// definition's worked out with the strip's cylinder carried on). The end is planned there
    /// as on the convex side, and the body is the definition's.
    #[test]
    fn a_round_past_a_smooth_edge_of_a_cove_rests_on_the_face_past_the_edge() {
        for (what, part, chain, r, volume) in [
            ("own1 cove A 2.0", &OWN1, A, 2.0, 30276.39566265803),
            ("own1 cove B 2.0", &OWN1, B, 2.0, 30294.85218791466),
            ("own1u cove A 2.0", &OWN1U, A, 2.0, 30276.39566265803),
            ("own1u cove B 2.0", &OWN1U, B, 2.0, 30294.85218791466),
        ] {
            let made = round(part, Side::Cove, chain, ORDER, None, r)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_definition(what, &made, Side::Cove, volume, 1e-5, &[]);
        }
    }

    /// Known limits, as on main: where the end face crosses the ball section at a smooth edge
    /// twice (own1 B at 0.93, own2 B at 1.45: between the radius at which the section's foot on
    /// the chain's plane passes the end face and the one at which the section leaves it) the
    /// end is not planned, and the outcome is main's: the merge's trim leaks. Nothing that
    /// built is refused.
    #[test]
    fn an_end_face_crossing_a_ball_section_at_the_smooth_edge_twice_is_built_as_on_main() {
        for (part, r) in [(&OWN1, 0.93), (&OWN2, 1.45)] {
            let got = round(part, Side::Convex, B, ORDER, None, r);
            assert!(
                matches!(
                    &got,
                    Err(Error::BlendFailed {
                        class: solidcore::error::ErrorKind::TrimLeaks,
                        status: 1001,
                        ..
                    })
                ),
                "B {r}: {:?}",
                got.err()
            );
        }
    }

    /// Just past the radius at which the end face last touches the ball section at the smooth
    /// edge (own1: 0.9398270979230066; own2: 1.459159173662254) the end face crosses the section
    /// nowhere and both feet of the section are far behind it, but the arc between them is
    /// within the tolerance of it: 1.06e-6 at own1's radius here and 1.16e-6 at own2's, from
    /// the closed form, against the 4e-5 the pass has on these bodies. That the end face is
    /// clear of the section is not certified there, the end is not planned, and the outcome is
    /// main's. 1e-4 past the radius the arc is 1.06e-4 off, the end is planned, and the body is
    /// the definition's.
    ///
    /// With the strip held as one face (own1u) main's outcome was `CornerEdgesNotComputed`. That
    /// corner now waits for the round's end, which is then solved, so the body is the
    /// definition's here too. Its volume is own1's 1e-4 past the radius, 30298.43512, and what
    /// the round takes off between the two radii (9.9e-5 apart): the volume falls about as the
    /// radius squared, by 0.21943 from there to radius 1 (30298.21570), so by 3.54 to 3.65 for
    /// each mm there, 0.00035 to 0.00036 here: 30298.43548.
    #[test]
    fn an_end_face_within_the_tolerance_of_a_ball_section_at_the_smooth_edge_is_built_as_on_main() {
        use solidcore::error::ErrorKind;
        for (what, part, r, class) in [
            ("own1", &OWN1, 0.939_828_097_923_006_6, ErrorKind::TrimLeaks),
            ("own2", &OWN2, 1.459_160_173_662, ErrorKind::TrimLeaks),
        ] {
            let got = round(part, Side::Convex, B, ORDER, None, r);
            assert!(
                matches!(&got, Err(Error::BlendFailed { class: c, status: 1001, .. }) if *c == class),
                "{what} {r}: {:?}",
                got.err()
            );
        }
        let r = 0.939_828_097_923_006_6;
        let made = round(&OWN1U, Side::Convex, B, ORDER, None, r).unwrap();
        assert_definition("own1u", &made, Side::Convex, 30298.43548, 1e-4, &[]);
        no_gouge("own1u", &OWN1U, Side::Convex, B, r, &made);
        let made = round(&OWN1, Side::Convex, B, ORDER, None, 0.939_927_097_923_006_5).unwrap();
        assert_definition(
            "own1 B 0.9399270979230065",
            &made,
            Side::Convex,
            30298.4351240449,
            1e-5,
            &[],
        );
    }

    /// The geometry of each solver of own1u's chain past its event at radius 1, built by the
    /// executive's stage in one session and solver by solver through
    /// `FilletSession::calc_solver_geometry` in another: the same pieces. The solver whose
    /// end is planned has its piece on the slanted plane either way (the End's two rail-end
    /// vertices are made before both entries and placed by the pieces).
    #[test]
    fn a_planned_end_s_pieces_are_built_by_the_single_solver_entry_as_by_the_executive() {
        use solidcore::blend::fillet_executive::session::{FilletObject, FilletSession};
        use solidcore::blend::fillet_geom::p1::FilletSurfaceStorage;
        use solidcore::query::api_queries::edge_closest_point;
        fixes();
        // per solver: the middle point of each of its geometries' surfaces
        let pieces = |single: bool| -> Vec<Vec<solidcore::Vec3>> {
            let (mut k, mut target) = common::kernel_copy(&body(&OWN1U, Side::Convex));
            // the stages below leave out the executive's reach of the trace to the rails,
            // which a session does not offer apart: its flag is off
            k.fixes.fillet_trace_reaches_rails = false;
            let picks = OWN1U.picks();
            let edges: Vec<_> = [picks[0], picks[1]]
                .iter()
                .map(|p| {
                    let p = solidcore::Vec3::new(p[0], p[1], p[2]);
                    let found: Vec<_> = target
                        .edge_list()
                        .iter()
                        .copied()
                        .filter(|&e| {
                            edge_closest_point(&k, &target, e, p)
                                .is_ok_and(|near| near.closest.distance < 1e-6)
                        })
                        .collect();
                    assert_eq!(found.len(), 1, "{p:?}");
                    found[0]
                })
                .collect();
            let mut session = FilletSession::new(&mut k, &mut target).unwrap();
            session
                .prepare_constant_radius_edges(&mut k, &edges, 1.0, 1, 1, 1.0)
                .unwrap();
            session.create_corners(&k, None).unwrap();
            let ids: Vec<_> = session
                .executive()
                .solvers
                .iter()
                .map(|object| match object {
                    FilletObject::Solver(id) => *id,
                    other => panic!("not a solver: {other:?}"),
                })
                .collect();
            session
                .with_filleting_context(&mut k, |session, k| {
                    session.process_smooth_edge_sequences(k)?;
                    session.create_corner_vertices(k)?;
                    session.adjust_corner_topology(k)?;
                    if single {
                        for &id in &ids {
                            session.calc_solver_geometry(k, id)?;
                        }
                        Ok(())
                    } else {
                        session.calculate_solver_geometry(k)
                    }
                })
                .unwrap();
            ids.iter()
                .map(|&id| {
                    session
                        .solver(id)
                        .unwrap()
                        .base()
                        .fillet_geoms()
                        .iter()
                        .map(|&g| {
                            let geometry = session.pseudo_brep().geom(g).unwrap();
                            let Some(FilletSurfaceStorage::Owned(surface)) =
                                &geometry.fillet_surface
                            else {
                                panic!("a geometry without its surface");
                            };
                            let uv = surface.natural_uv_domain_with_nurb(&k).unwrap().mid();
                            surface.evaluate_point(&k, uv).unwrap()
                        })
                        .collect()
                })
                .collect()
        };
        let (by_executive, one_by_one) = (pieces(false), pieces(true));
        // the wall's piece; the strip's face and the slanted plane past its smooth edge
        let counts: Vec<usize> = by_executive.iter().map(Vec::len).collect();
        assert_eq!(counts, [1, 2]);
        assert_eq!(
            one_by_one.iter().map(Vec::len).collect::<Vec<_>>(),
            counts,
            "the single-solver entry"
        );
        for (a, b) in by_executive
            .iter()
            .flatten()
            .zip(one_by_one.iter().flatten())
        {
            assert!(a.distance(*b) <= 1e-12, "{a:?} against {b:?}");
        }
    }

    /// A chain past its event and an ordinary round far from it in one call are the two rounds
    /// made apart: the volume is the two volumes less the part's, whichever is picked first.
    /// (The end past the smooth edge is cut by the merge of the whole call's sheet with the
    /// body, which the far round then goes through too.)
    #[test]
    fn a_round_past_a_smooth_edge_and_a_far_round_in_one_call_are_the_two_apart() {
        fixes();
        for (what, part, case, far) in [
            ("own1", &OWN1, &OWN1_B[1], [-15.0, 0.0, 6.0]),
            ("own1u", &OWN1U, &OWN1_B[1], [-15.0, 0.0, 6.0]),
            ("own2", &OWN2, &OWN2_B[1], [-16.0, 0.0, 11.0]),
            ("own2u", &OWN2U, &OWN2_B[1], [-16.0, 0.0, 11.0]),
        ] {
            let alone = body(part, Side::Convex);
            let edge = edge_at(&alone, far);
            blend(&alone, Blend::Round, &[edge], &[1.0], &[], Corners::Filled).unwrap();
            let expected = case.volume + alone.volume(1e-12).unwrap() - part.v0;
            for far_first in [false, true] {
                let what = format!("{what} {} far first: {far_first}", case.r);
                let made = body(part, Side::Convex);
                let picks = part.picks();
                let (b0, b1) = (edge_at(&made, picks[0]), edge_at(&made, picks[1]));
                let edge = edge_at(&made, far);
                let (edges, sizes) = if far_first {
                    ([edge, b0, b1], [1.0, case.r, case.r])
                } else {
                    ([b0, b1, edge], [case.r, case.r, 1.0])
                };
                blend(&made, Blend::Round, &edges, &sizes, &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert_definition(&what, &made, Side::Convex, expected, 1e-5, case.vertices);
            }
        }
    }

    /// A radius that is no radius is refused as an argument on a planned chain too, the body
    /// as it was.
    #[test]
    fn a_radius_that_is_no_size_is_refused_on_a_chain_past_a_smooth_edge() {
        fixes();
        for r in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
            let b = body(&OWN1, Side::Convex);
            let picks = OWN1.picks();
            let edges = [edge_at(&b, picks[0]), edge_at(&b, picks[1])];
            let got = blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled);
            assert!(got.is_err(), "radius {r}: built");
            assert_eq!(
                b.volume(1e-12).unwrap().to_bits(),
                OWN1.v0.to_bits(),
                "radius {r}"
            );
        }
    }

    /// All four edges at a radius past the one at which the ball that touches E, S and the
    /// side has its contact on the smooth edge L|P (own1: 1.2518324527045732, own2: 55/34):
    /// the definition's volume and vertices. `q` is that ball's contact with the slanted
    /// plane, where the two rounds' side rails meet; then `Q_B` on the sharp edge S/E, where
    /// the step round's rail on S ends, and `Q_AB` on the end face, where the mitre starts;
    /// then feet of the step round's ball sections at W|U and L|P.
    struct PastTheJoint {
        what: &'static str,
        r: f64,
        volume: f64,
        /// Faces of the rounds with the strip split in two faces.
        faces: usize,
        vertices: &'static [[f64; 3]],
    }

    const OWN1_ALL: [PastTheJoint; 3] = [
        PastTheJoint {
            what: "own1 four edges 1.5",
            r: 1.5,
            volume: 30283.23251235344,
            faces: 6,
            vertices: &[
                [13.5, 19.917398574798867, 29.80175657951728],
                [15.0, 18.349724928425076, 31.0],
                [15.0, 18.745549294106237, 30.925274024724363],
                [14.049290499044456, 19.903822760896634, 30.040073849626403],
                [15.0, 18.615384615384617, 30.576923076923077],
                [11.378679656440358, 20.5, 32.5],
                [12.439339828220179, 19.0, 33.56066017177982],
                [13.30175657951728, 20.0, 30.0],
                [14.362416751297102, 18.615384615384617, 31.6375832487029],
            ],
        },
        PastTheJoint {
            what: "own1 four edges 2.0",
            r: 2.0,
            volume: 30270.072977772037,
            faces: 6,
            vertices: &[
                [13.0, 19.7509758775096, 29.402342106023042],
                [15.0, 17.66074434901121, 31.0],
                [15.0, 18.20372233365977, 30.894161109734213],
                [14.655983346337987, 19.18905918842846, 30.337892004821477],
                [15.0, 18.153846153846153, 30.76923076923077],
                [10.67157287525381, 20.5, 32.5],
                [12.085786437626904, 18.5, 33.91421356237309],
                [12.40234210602304, 20.0, 30.0],
                [13.816555668396136, 18.153846153846153, 32.183444331603866],
            ],
        },
        // past the radius at which the mitre leaves the end round's piece on the strip
        // (2.2835179738781153): the step round's piece on the slanted plane meets only the
        // end round's piece on that plane
        PastTheJoint {
            what: "own1 four edges 2.4",
            r: 2.4,
            volume: 30256.76465296511,
            faces: 5,
            vertices: &[
                [12.6, 19.617837719678185, 29.08281052722765],
                [15.0, 17.10955988548012, 31.0],
                [15.0, 17.763361259136197, 30.872067021926874],
                [10.105887450304571, 20.5, 32.5],
                [11.802943725152286, 18.1, 34.19705627484771],
                [11.682810527227648, 20.0, 30.0],
                [13.379866802075362, 17.784615384615385, 32.62013319792464],
            ],
        },
    ];

    const OWN2_ALL: [PastTheJoint; 1] = [PastTheJoint {
        what: "own2 four edges 1.75",
        r: 1.75,
        volume: 24050.658470212613,
        faces: 6,
        vertices: &[
            [14.568181818181818, 19.87727272727273, 26.836363636363636],
            [16.0, 18.2625, 29.0],
            [16.045945562509843, 18.717016023180285, 28.889730649976382],
            [15.307980352505778, 19.98461027046295, 27.348200777363527],
            [16.115384615384617, 18.6, 28.723076923076924],
            [11.75, 21.0, 30.0],
            [12.8, 19.25, 31.4],
            [14.35, 20.0, 27.0],
            [15.4, 18.6, 29.45],
        ],
    }];

    /// `case` on `part` and `side`: the definition's body within 1e-6, no ball of either round
    /// across the side, the rounds in as many faces as the case says (one fewer with the strip
    /// one face), all of them among the faces the blend reports as made.
    fn assert_past_the_joint(
        part: &Part,
        side: Side,
        order: [usize; 4],
        turn: Option<Turn>,
        case: &PastTheJoint,
    ) {
        fixes();
        let what = format!("{} {side:?} {order:?} {turn:?}", case.what);
        let made = body(part, side);
        let picks = part.picks();
        let edges: Vec<usize> = order
            .iter()
            .map(|&i| edge_at(&made, on_side(side, picks[i])))
            .collect();
        let options = turn.map_or_else(BlendOptions::default, |turn| BlendOptions {
            turn,
            ..BlendOptions::default()
        });
        let blended = blend_with(
            &made,
            Blend::Round,
            &edges,
            &[case.r; 4],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_definition(&what, &made, side, case.volume, 1e-6, case.vertices);
        let rounds = round_faces(&what, part, side, ALL, case.r, &made);
        let faces = case.faces - usize::from(part.unsplit);
        assert_eq!(rounds.len(), faces, "{what}: {rounds:?}");
        // the made faces: every face of the rounds (a chain's blend alone lists the riser its
        // round ends on with them), each a face of the result, none twice
        let count = made.counts().unwrap()[0];
        for (face, support) in &rounds {
            assert!(
                blended.made.contains(face),
                "{what}: face {face} of the rounds, on {support:?}, is not among the made faces {:?}",
                blended.made
            );
        }
        assert!(blended.made.windows(2).all(|w| w[0] < w[1]), "{what}");
        assert!(blended.made.iter().all(|&i| i < count), "{what}");
        assert_eq!(blended.dropped, [false; 4], "{what}");
        assert!(blended.holes.is_empty(), "{what}");
    }

    /// The edges of the step and of the end face, rounded in one call past the radius at which
    /// their corner's ball leaves the faces at the vertex where they meet: its contact with
    /// the side has crossed the smooth edge L|P onto the slanted plane, and each round has
    /// left the strip before its end. The body is the body with each chain rounded alone,
    /// intersected: the step round on W, the strip and P, the end round on P and the strip,
    /// cut by each other in their mitre from `Q_AB` on the end face to `q` on the side, the
    /// edge S/E sharp down to `Q_B`. Before: `BlendFailed { class: Failed, status: 1001,
    /// "Fillet Corner Error: Vertex Computation Failure" }`.
    #[test]
    fn two_rounds_whose_corner_ball_rests_past_a_smooth_edge_cross_in_their_mitre() {
        for case in &OWN1_ALL {
            assert_past_the_joint(&OWN1, Side::Convex, ORDER, None, case);
        }
        for case in &OWN2_ALL {
            assert_past_the_joint(&OWN2, Side::Convex, ORDER, None, case);
        }
    }

    /// The same with the strip held as one face: the same bodies.
    #[test]
    fn two_rounds_whose_corner_ball_rests_past_a_one_face_strip_are_the_same_body() {
        for case in &OWN1_ALL {
            assert_past_the_joint(&OWN1U, Side::Convex, ORDER, None, case);
        }
        for case in &OWN2_ALL {
            assert_past_the_joint(&OWN2U, Side::Convex, ORDER, None, case);
        }
    }

    /// The mirrored part, the picks in other orders and each way of turning give the same
    /// body (mirrored).
    #[test]
    fn two_rounds_past_a_smooth_edge_are_the_same_mirrored_in_any_pick_order_and_turn() {
        let case = &OWN1_ALL[1];
        assert_past_the_joint(&OWN1, Side::Mirror, ORDER, None, case);
        for order in [[3, 2, 1, 0], [2, 0, 3, 1], [1, 3, 0, 2]] {
            assert_past_the_joint(&OWN1, Side::Convex, order, None, case);
        }
        for turn in [Turn::Mitre, Turn::MitreFirst] {
            assert_past_the_joint(&OWN1, Side::Convex, ORDER, Some(turn), case);
        }
        // a swept turn is not built at a vertex of four edges: refused as on main
        let swept = round(&OWN1, Side::Convex, ALL, ORDER, Some(Turn::Swept), case.r);
        assert!(
            matches!(swept, Err(Error::TurnRefused { .. })),
            "{:?}",
            swept.err()
        );
        assert_past_the_joint(&OWN2, Side::Mirror, [2, 3, 0, 1], None, &OWN2_ALL[0]);
    }

    /// The kernel's plan of that corner, against its closed form on own1. The ball's centre
    /// is `r` under E (x = 15) and S (x + z = 46): on the line x = 15 - r,
    /// z = 31 + r (1 - sqrt 2). Its contact with the slanted plane P (through (y, z) = (20, 30),
    /// outward normal (0, 12/13, -5/13)) is the centre moved `r` along that normal, and lies
    /// on P, below the tangent line z = 30, for r > 1 / (sqrt 2 - 1 + 5/13) =
    /// 1.2518324527045732: there the corner is planned, with that bound; under it the ball
    /// rests on the strip, a face at the vertex, and nothing is planned. On the cove side the
    /// ball rests on the faces at the vertex at these radii.
    #[test]
    fn the_corner_ball_past_a_smooth_edge_is_planned_where_its_closed_form_puts_it() {
        use solidcore::blend::joint_corner::{may_apply, plan};
        use solidcore::query::api_queries::edge_closest_point;
        use solidcore::Vec3;
        // SolidCraft's tangent chain's angle, 2 degrees: the one the blend plans with
        const TANGENT: f64 = 0.034_906_585_039_886_59;
        fixes();
        let bound = 1.0 / (std::f64::consts::SQRT_2 - 1.0 + 5.0 / 13.0);
        assert!((bound - 1.251_832_452_704_573_2).abs() <= 1e-15);
        let planned = |part: &Part, side: Side, r: f64| {
            let (k, mut b) = common::kernel_copy(&body(part, side));
            let edges: Vec<_> = part
                .picks()
                .iter()
                .map(|&p| {
                    let p = on_side(side, p);
                    let p = Vec3::new(p[0], p[1], p[2]);
                    let found: Vec<_> = b
                        .edge_list()
                        .iter()
                        .copied()
                        .filter(|&e| {
                            edge_closest_point(&k, &b, e, p)
                                .is_ok_and(|near| near.closest.distance < 1e-6)
                        })
                        .collect();
                    assert_eq!(found.len(), 1, "{p:?}");
                    found[0]
                })
                .collect();
            let may = may_apply(&k, &b, &edges, &[r]).unwrap();
            let corners = plan(&k, &mut b, &edges, &[r], TANGENT).unwrap();
            assert!(may || corners.is_empty(), "a plan the first read denies");
            corners
        };
        for part in [&OWN1, &OWN1U] {
            for r in [1.26, 1.5, 2.0, 2.4] {
                let corners = planned(part, Side::Convex, r);
                let [corner] = &corners[..] else {
                    panic!("r {r}: {corners:?}");
                };
                let z = 31.0 + r * (1.0 - std::f64::consts::SQRT_2);
                let y = 20.0 + (5.0 * (z - 30.0) - 13.0 * r) / 12.0;
                let centre = Vec3::new(15.0 - r, y, z);
                let foot = centre + Vec3::new(0.0, 12.0 / 13.0, -5.0 / 13.0) * r;
                assert!(corner.centre.distance(centre) <= 1e-12, "r {r}: {corner:?}");
                assert!(corner.foot.distance(foot) <= 1e-12, "r {r}: {corner:?}");
                assert!(foot.z < 30.0);
                assert!(
                    corner
                        .at
                        .distance(Vec3::new(15.0, 20.324_555_320_336_76, 31.0))
                        <= 1e-9
                );
                assert_eq!(corner.radius.to_bits(), r.to_bits());
                let below = corner.own_below.unwrap();
                assert!((below - bound).abs() <= 1e-12, "r {r}: {below}");
                let fits = corner.own_fits.unwrap();
                assert!(fits < below && below - fits < 0.05, "r {r}: {fits}");
            }
            for r in [0.5, 1.0, 1.25] {
                assert!(planned(part, Side::Convex, r).is_empty(), "r {r}");
            }
            for r in [1.0, 1.5, 2.0] {
                assert!(planned(part, Side::Cove, r).is_empty(), "cove r {r}");
            }
        }
        // the mirrored part: the same ball, mirrored
        let corners = planned(&OWN1, Side::Mirror, 1.5);
        assert_eq!(corners.len(), 1);
        let q = corners[0].foot;
        let want = Vec3::new(13.5, -19.917_398_574_798_867, 29.801_756_579_517_28);
        assert!(q.distance(want) <= 1e-12, "{q:?}");
        // a chain alone, or the two chains at two radii, have no corner to plan
        let (k, mut b) = common::kernel_copy(&body(&OWN1, Side::Convex));
        let all: Vec<_> = b.edge_list().to_vec();
        assert!(plan(&k, &mut b, &all[..1], &[1.5], TANGENT)
            .unwrap()
            .is_empty());
    }

    /// A sheet's edges bound no material: there is no ball inside the body, so no corner of
    /// it is planned, and its rounds are built as before. The sheet is the top, the front and
    /// the right face of the box from 0 to 10; the top's and the front's edges with the right
    /// face are rounded at 1, the crease between the top and the front left sharp, the same
    /// three-edge vertex as the planned corner's. The rounds meet in a mitre in the plane
    /// y + z = 10: each is a quarter cylinder of radius 1 from the mitre to the sheet's
    /// border, 9 pi / 2 + 1 in area; the top and the front keep 9 x 10 each and the right
    /// face 9 x 9: 263 + 9 pi in all. Before, the plan asked whether a sheet's edge is
    /// concave, which is an error on an edge that bounds no material, and the round failed
    /// with status 1001.
    #[test]
    fn two_rounds_meeting_at_a_sheet_s_corner_are_not_planned_and_build_as_before() {
        use solidcore::blend::fillet_solver::p5::edge_bounds_material;
        use solidcore::blend::joint_corner::{may_apply, plan};
        use solidcore::query::api_queries::edge_closest_point;
        use solidcore::Vec3;
        use solidcore_ops::query::Query;
        use solidcore_ops::trim::remove_faces;
        const TANGENT: f64 = 0.034_906_585_039_886_59;
        fixes();
        let sheet = || {
            let solid = make_box([0.0; 3], [10.0; 3]).unwrap();
            let (record, order) = solid.to_record().unwrap();
            let query = Query::new(&record);
            let gone: Vec<usize> = [[5.0, 5.0, 0.0], [5.0, 10.0, 5.0], [0.0, 5.0, 5.0]]
                .into_iter()
                .map(|p| {
                    let p = solidcore_record::Vec3 {
                        x: p[0],
                        y: p[1],
                        z: p[2],
                    };
                    let at = query.faces_at(p, 1e-9);
                    assert_eq!(at.len(), 1);
                    at[0].1
                })
                .collect();
            let sheet = remove_faces(&solid, &order, &gone).unwrap();
            assert_eq!(sheet.counts().unwrap(), [3, 9, 7]);
            sheet
        };
        let picks = [[10.0, 5.0, 10.0], [10.0, 0.0, 5.0]];
        // the kernel's read: the picked edges bound no material, so there is nothing to plan,
        // and the first read says so
        let (k, mut b) = common::kernel_copy(&sheet());
        let edges: Vec<_> = picks
            .iter()
            .map(|p| {
                let p = Vec3::new(p[0], p[1], p[2]);
                let found: Vec<_> = b
                    .edge_list()
                    .iter()
                    .copied()
                    .filter(|&e| {
                        edge_closest_point(&k, &b, e, p)
                            .is_ok_and(|near| near.closest.distance < 1e-6)
                    })
                    .collect();
                assert_eq!(found.len(), 1, "{p:?}");
                found[0]
            })
            .collect();
        for &e in &edges {
            assert!(!edge_bounds_material(&b, e).unwrap());
        }
        assert!(!may_apply(&k, &b, &edges, &[1.0]).unwrap());
        assert!(plan(&k, &mut b, &edges, &[1.0], TANGENT)
            .unwrap()
            .is_empty());
        // the rounds
        let made = sheet();
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&made, p)).collect();
        blend(&made, Blend::Round, &edges, &[1.0; 2], &[], Corners::Filled).unwrap();
        assert_eq!(made.counts().unwrap()[0], 5);
        let area = made.area(1e-8).unwrap();
        let want = 263.0 + 9.0 * PI;
        assert!((area - want).abs() <= 1e-6, "{area} for {want}");
    }

    /// Past the radius up to which each chain alone is built (own1: chain A's second event,
    /// 2.6; own2: 65/32) the four edges are refused as too large, naming a radius that
    /// builds, the body as it was. Before: own1 was refused naming no size (0), or with the
    /// strip one face failed with status 1001; own2 named 0.99.
    #[test]
    fn two_rounds_past_a_smooth_edge_that_do_not_build_are_refused_naming_a_radius_that_builds() {
        for (what, part, r) in [("own1", &OWN1, 2.7), ("own2", &OWN2, 2.5)] {
            fixes();
            let b = body(part, Side::Convex);
            let picks = part.picks();
            let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
            let got = blend(&b, Blend::Round, &edges, &[r; 4], &[], Corners::Filled);
            let Err(Error::TooLarge {
                size, builds: true, ..
            }) = got
            else {
                panic!("{what} {r}: {got:?}");
            };
            assert!(size > 0.0 && size < r, "{what} {r}: names {size}");
            assert_eq!(b.volume(1e-12).unwrap().to_bits(), part.v0.to_bits());
            let made = round(part, Side::Convex, ALL, ORDER, None, size)
                .unwrap_or_else(|e| panic!("{what} at the size named, {size}: {e:?}"));
            assert!(made.check(CheckLevel::All).unwrap().is_valid());
            assert!(made.volume(1e-12).unwrap() < part.v0);
        }
    }

    /// The four edges and a concave edge far from their corner (the foot of the upper block's
    /// back, x = -10 at z = 31), rounded in one call. A concave edge's round adds material:
    /// here 24 (1 - pi / 4) r^2, the spandrel of its quarter circle along the edge's 24 (the
    /// side cuts both ends of the round at one slant). The body with a chain rounded alone
    /// lacks it, so the intersection of the chains' bodies gave the body of the four edges
    /// without that round: valid, 11.588 short at 1.5, no edge reported as left out. The
    /// kernel plans nothing for a request with an edge that is not convex, and the rounds are
    /// built as before the plan: at their corner that is the corner's own failure, the body
    /// as it was. Whatever is built of such a request has every round asked for.
    #[test]
    fn two_rounds_past_a_smooth_edge_asked_with_a_concave_edge_never_lose_its_round() {
        use solidcore::blend::fillet_solver::p5::is_concave_edge;
        use solidcore::blend::joint_corner::plan;
        use solidcore::query::api_queries::edge_closest_point;
        use solidcore::Vec3;
        const TANGENT: f64 = 0.034_906_585_039_886_59;
        fixes();
        let case = &OWN1_ALL[0];
        let part = &OWN1;
        let mut points = part.picks().to_vec();
        points.push([-10.0, 8.0, 31.0]);
        // the kernel's read: the corner is planned for the four edges, and not with the fifth
        let (k, mut b) = common::kernel_copy(&body(part, Side::Convex));
        let picked: Vec<_> = points
            .iter()
            .map(|p| {
                let p = Vec3::new(p[0], p[1], p[2]);
                let found: Vec<_> = b
                    .edge_list()
                    .iter()
                    .copied()
                    .filter(|&e| {
                        edge_closest_point(&k, &b, e, p)
                            .is_ok_and(|near| near.closest.distance < 1e-6)
                    })
                    .collect();
                assert_eq!(found.len(), 1, "{p:?}");
                found[0]
            })
            .collect();
        for (i, &e) in picked.iter().enumerate() {
            assert_eq!(is_concave_edge(&k, &mut b, e).unwrap(), i == 4, "edge {i}");
        }
        let four = plan(&k, &mut b, &picked[..4], &[case.r], TANGENT).unwrap();
        assert_eq!(four.len(), 1);
        let five = plan(&k, &mut b, &picked, &[case.r], TANGENT).unwrap();
        assert!(five.is_empty(), "{five:?}");
        // the rounds
        let made = body(part, Side::Convex);
        let edges: Vec<usize> = points.iter().map(|&p| edge_at(&made, p)).collect();
        let got = blend(
            &made,
            Blend::Round,
            &edges,
            &[case.r; 5],
            &[],
            Corners::Filled,
        );
        let volume = made.volume(1e-12).unwrap();
        match got {
            Err(e) => assert_eq!(
                volume.to_bits(),
                part.v0.to_bits(),
                "refused ({e:?}) with the body changed"
            ),
            Ok(blended) => {
                let want = case.volume + 24.0 * (1.0 - PI / 4.0) * case.r * case.r;
                assert!(
                    (volume - want).abs() <= 1e-6,
                    "volume {volume}, with the five rounds {want}: {:e} off, the concave round {:e}",
                    volume - want,
                    want - case.volume
                );
                assert!(made.check(CheckLevel::All).unwrap().is_valid());
                assert_eq!(blended.dropped, [false; 5]);
            }
        }
    }

    /// The four edges and the wall's edge with the front of the upper block (x = 10, above the
    /// step). That edge meets chain B at the top of the step in a corner that is not planned
    /// (the third edge there, the step's with the front, is concave), which the blend builds
    /// with the two rounded together. It is far from the planned corner, so the body is the
    /// four edges' less what the fifth takes off the body with chain B alone:
    /// V(A, B, G) = V(A, B) + V(B, G) - V(B), the last two as the blend builds them where
    /// nothing is planned. Each chain took the first turn no chain of a planned corner with
    /// it had taken, so the fifth edge was rounded on chain A's copy and chain B on the other,
    /// and their corner was the two rounded apart, intersected: valid, no edge reported as
    /// left out, 0.4576 more than this at 1.5. Chains that meet in a corner that is not
    /// planned are rounded on one copy.
    #[test]
    fn a_round_meeting_a_planned_corner_s_chain_elsewhere_is_built_with_that_chain() {
        fixes();
        let case = &OWN1_ALL[0];
        let part = &OWN1;
        let picks = part.picks();
        let front = [10.0, part.y_w, 0.5 * (part.z_top + part.z_hi)];
        let volume_of = |points: &[[f64; 3]]| {
            let b = body(part, Side::Convex);
            let edges: Vec<usize> = points.iter().map(|&p| edge_at(&b, p)).collect();
            let sizes = vec![case.r; edges.len()];
            let blended = blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{points:?}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{points:?}");
            assert!(blended.dropped.iter().all(|dropped| !dropped), "{points:?}");
            assert!(blended.holes.is_empty(), "{points:?}");
            b.volume(1e-12).unwrap()
        };
        let chain_b = volume_of(&picks[..2]);
        let with_front = volume_of(&[picks[0], picks[1], front]);
        assert!(with_front < chain_b);
        let all = volume_of(&[picks[0], picks[1], picks[2], picks[3], front]);
        let want = case.volume + with_front - chain_b;
        assert!(
            (all - want).abs() <= 1e-6,
            "volume {all}, the four edges' less the fifth's share {want}: {:e} off",
            all - want
        );
    }
}

/// A block with a cove on its side, under an end that leans back from a line across the cove
/// (SolidCraft #40653). The block's profile in (y, z), drawn through x from -50: (-13, 0),
/// (12, 0), (12, 20), (22, 40), (-13, 40), with the hollow corner (12, 20) between the wall W
/// (y = 12) and the leaning side S rounded by the cove: a cylinder of radius `cove` about the
/// line through (12 + cove, z0) along x, z0 = 20 - cove tan(theta / 2), theta = atan(1 / 2) the
/// angle between W and S. The end face E, x = 15, stops at the ridge z = zr, a line across the
/// cove, and above the ridge the end is the plane L through it leaning back 30 degrees:
/// x = 15 - (z - zr) / sqrt(3).
///
/// The round of radius r of E's edge with W and the cove ends at the ridge. Its ball stays
/// tangent to E's plane and to the side W + C + S as a set: its centre is at x = 15 - r and r
/// under the side, so its contact passes from the wall onto the cove and, above the ridge, from
/// the cove onto S, each at the tangent line, with its foot on E's plane past the ridge. The
/// round is a cylinder on W, a torus on the cove and a cylinder on S, the last two cut by L from
/// Q, the end of the rail on E at the ridge, through K, where L crosses the ball section at the
/// tangent line of the cove with S, to R, the end of the rail on S at z = zr + sqrt(3) r.
///
/// The definition's volume: a point of the block at a depth t < r under the side and at
/// x > 15 - r is taken off where no ball holds it, `(x - (15 - r))^2 + (r - t)^2 > r^2`, so the
/// round takes the integral over the strip 0 < t < r under the side of
/// `max(0, xmax(z) - (15 - r) - sqrt(2 r t - t^2))`, xmax the end's x at the height z. The
/// values below are that integral under W, under the cove (in polar coordinates about its
/// axis) and under S, in closed form along the side and by Gauss-Legendre quadrature at 40
/// digits over t, split where the limits change form; a cubature of the same set over (y, z)
/// without the three zones agrees to its 1e-3.
mod cove_under_a_leaning_end {
    use super::*;
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_ops::PointClass;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    #[derive(Clone, Copy, Debug)]
    pub struct Block {
        pub cove: f64,
        /// The cove is made by rounding the profile's corner, not drawn in the profile.
        pub rounded: bool,
        /// The body is read back from its record, as an application holds a body and as a
        /// STEP file gives it: the end face's plane then spans the face, z from 0 to the
        /// ridge, where the built body's spans the cut's outline, z from -6.
        pub recorded: bool,
    }

    /// The cove drawn in the profile.
    const fn drawn(cove: f64) -> Block {
        Block {
            cove,
            rounded: false,
            recorded: false,
        }
    }

    impl Block {
        fn theta() -> f64 {
            det::atan2(1.0, 2.0)
        }
        /// The height of the tangent line of the wall with the cove.
        fn z0(&self) -> f64 {
            20.0 - self.cove * (5.0_f64.sqrt() - 2.0)
        }
        /// The height of the ridge, `cove (1 - cos 30 deg)` above that line.
        fn ridge(&self) -> f64 {
            self.z0() + self.cove * (1.0 - 0.75_f64.sqrt())
        }
        /// The tangent line of the cove with S, in (y, z).
        fn t(&self) -> [f64; 2] {
            let th = Self::theta();
            [
                12.0 + self.cove - self.cove * det::cos(th),
                self.z0() + self.cove * det::sin(th),
            ]
        }
        fn profile(&self) -> Region2 {
            let v = Vec2::new;
            let (r, z0, t) = (self.cove, self.z0(), self.t());
            let mut segs = vec![Seg2::Line {
                a: v(-13.0, 0.0),
                b: v(12.0, 0.0),
            }];
            if self.rounded {
                segs.push(Seg2::Line {
                    a: v(12.0, 0.0),
                    b: v(12.0, 20.0),
                });
                segs.push(Seg2::Line {
                    a: v(12.0, 20.0),
                    b: v(22.0, 40.0),
                });
            } else {
                segs.push(Seg2::Line {
                    a: v(12.0, 0.0),
                    b: v(12.0, z0),
                });
                segs.push(Seg2::Arc {
                    center: v(12.0 + r, z0),
                    radius: r,
                    start: PI,
                    sweep: -Self::theta(),
                });
                segs.push(Seg2::Line {
                    a: v(t[0], t[1]),
                    b: v(22.0, 40.0),
                });
            }
            segs.push(Seg2::Line {
                a: v(22.0, 40.0),
                b: v(-13.0, 40.0),
            });
            segs.push(Seg2::Line {
                a: v(-13.0, 40.0),
                b: v(-13.0, 0.0),
            });
            Region2 {
                outer: Loop2 { segs },
                holes: vec![],
            }
        }

        pub fn build(&self) -> Body {
            let b = extrude_planar_regions(&Plane::YZ, &[self.profile()], -50.0, 60.0).unwrap();
            if self.rounded {
                let e = edge_at(&b, [0.0, 12.0, 20.0]);
                blend(&b, Blend::Round, &[e], &[self.cove], &[], Corners::Filled).unwrap();
            }
            let zr = self.ridge();
            let xt = 15.0 - (46.0 - zr) / 3.0_f64.sqrt();
            // (x, z) drawn as (x, -z) on the XZ plane
            let outline = [
                [-70.0, -6.0],
                [15.0, -6.0],
                [15.0, zr],
                [xt, 46.0],
                [-70.0, 46.0],
            ];
            let mut points: Vec<Vec2> = outline.iter().map(|q| Vec2::new(q[0], -q[1])).collect();
            points.reverse();
            let region = Region2 {
                outer: Loop2::polygon(&points),
                holes: vec![],
            };
            let prism = extrude_planar_regions(&Plane::XZ, &[region], -70.0, 70.0).unwrap();
            let made = boolean(b, prism, BooleanOp::Intersect).unwrap().unwrap();
            if !self.recorded {
                return made;
            }
            let (record, _) = made.to_record().unwrap();
            Body::from_record(&record, true).unwrap().0
        }

        /// The round of radius `r` of E's edge with the cove, picked 0.12 below the ridge, and
        /// with the wall.
        pub fn round(&self, r: f64) -> Result<Body, Error> {
            fixes();
            let b = self.build();
            let z = self.ridge() - 0.12;
            let d = z - self.z0();
            let on_cove = [
                15.0,
                12.0 + self.cove - (self.cove * self.cove - d * d).sqrt(),
                z,
            ];
            let chain = [
                edge_at(&b, on_cove),
                edge_at(&b, [15.0, 12.0, 0.5 * self.z0()]),
            ];
            blend(&b, Blend::Round, &chain, &[r, r], &[], Corners::Filled)?;
            Ok(b)
        }

        /// The distance from (y, z) to the side as a set: the wall up to its tangent line with
        /// the cove, the cove inside its sector, S from its tangent line to the top.
        fn side_distance(&self, y: f64, z: f64) -> f64 {
            let (r, z0, th, t) = (self.cove, self.z0(), Self::theta(), self.t());
            let wall = det::hypot(y - 12.0, z - z.clamp(0.0, z0));
            let yc = 12.0 + r;
            let angle = det::atan2(z - z0, yc - y).clamp(0.0, th);
            let cove = det::hypot(
                y - (yc - r * det::cos(angle)),
                z - (z0 + r * det::sin(angle)),
            );
            let along = [det::sin(th), det::cos(th)];
            let s = ((y - t[0]) * along[0] + (z - t[1]) * along[1])
                .clamp(0.0, (40.0 - t[1]) / along[1]);
            let slant = det::hypot(y - t[0] - s * along[0], z - t[1] - s * along[1]);
            wall.min(cove).min(slant)
        }

        /// The vertices of the round of radius `r` that closed forms give: Q and R, the foot
        /// on the side of the ball section at the tangent line of the cove with S, the feet
        /// of the section at the tangent line of the wall with the cove, and the feet on the
        /// bottom.
        fn vertices(&self, r: f64) -> Vec<[f64; 3]> {
            let (z0, zr, t) = (self.z0(), self.ridge(), self.t());
            let reach = self.cove + r;
            let q = 12.0 + self.cove - (reach * reach - (zr - z0) * (zr - z0)).sqrt();
            let zs = zr + 3.0_f64.sqrt() * r;
            vec![
                [15.0, q, zr],
                [15.0 - r, t[0] + 0.5 * (zs - t[1]), zs],
                [15.0 - r, t[0], t[1]],
                [15.0, 12.0 - r, z0],
                [15.0 - r, 12.0, z0],
                [15.0, 12.0 - r, 0.0],
                [15.0 - r, 12.0, 0.0],
            ]
        }
    }

    /// The round of radius `r` of `block` is the definition's: valid at every check level, of
    /// the definition's `volume` within 1e-6, with a vertex within 1e-9 of each of
    /// [`Block::vertices`] and of `k`, and of three faces every sampled point of which lies on
    /// a ball of radius `r` whose centre (the point `r` along the face's normal, on one side
    /// of it) is at x = 15 - r and `r` from the side as a set ([`Block::side_distance`]),
    /// within 1e-9, and not outside the block. A face of the
    /// round is one with a point inside it off the block's boundary; the samples are 9 points
    /// along each of its edges and those of a 9 x 9 grid of the box of their parameters on
    /// the surface that are in the face.
    fn assert_definition(block: Block, r: f64, volume: f64, k: [f64; 3]) {
        use solidcore::nurbs::knots::Side as KnotSide;
        use solidcore::query::api_queries::surface_closest_point;
        use solidcore::query::face::p1::point_on_face;
        use solidcore::topology::{edge, face::p2 as face};
        const TOL: f64 = 1e-9;
        let what = format!("{block:?} r {r}");
        let made = block.round(r).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(
            made.check(CheckLevel::All).unwrap().is_valid(),
            "{what}: not valid"
        );
        let got = made.volume(1e-12).unwrap();
        assert!(
            (got - volume).abs() <= 1e-6,
            "{what}: volume {got}, the definition's {volume} (off by {:e})",
            got - volume
        );
        for want in block.vertices(r).into_iter().chain([k]) {
            let d = nearest_vertex(&made, want);
            assert!(d <= TOL, "{what}: no vertex at {want:?} (nearest {d:e})");
        }
        let input = block.build();
        let within = made.tolerance().unwrap();
        let (kernel, mut b) = common::kernel_copy(&made);
        let faces: Vec<_> = b.face_list().to_vec();
        let edges: Vec<_> = b.edge_list().to_vec();
        let mut round_faces = 0;
        for f in faces {
            let surface = face::surface(&b, f).unwrap().unwrap().clone();
            let mut rim = vec![];
            for &e in &edges {
                if !edge::faces(&b, e, None).unwrap().contains(&f) {
                    continue;
                }
                let record = b.edge(e).unwrap();
                let (curve, ivl) = (record.curve.as_ref().unwrap(), record.interval);
                for i in 0..9 {
                    let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 8.0;
                    rim.push(curve.evaluate_point(&kernel, t).unwrap());
                }
            }
            let uvs: Vec<_> = rim
                .iter()
                .map(|&p| surface_closest_point(&kernel, &surface, p).unwrap().uvs[0])
                .collect();
            let low = uvs
                .iter()
                .fold([f64::INFINITY; 2], |m, uv| [m[0].min(uv.x), m[1].min(uv.y)]);
            let high = uvs.iter().fold([f64::NEG_INFINITY; 2], |m, uv| {
                [m[0].max(uv.x), m[1].max(uv.y)]
            });
            let mut inside = vec![];
            for i in 1..=9 {
                for j in 1..=9 {
                    let uv = solidcore::Vec2::new(
                        low[0] + (high[0] - low[0]) * f64::from(i) / 10.0,
                        low[1] + (high[1] - low[1]) * f64::from(j) / 10.0,
                    );
                    let p = surface.evaluate_point(&kernel, uv).unwrap();
                    if point_on_face(&kernel, &mut b, f, p, 1e-7)
                        .unwrap()
                        .is_some()
                    {
                        inside.push(p);
                    }
                }
            }
            let class = |p: solidcore::Vec3| input.classify_point([p.x, p.y, p.z]).unwrap();
            if inside
                .first()
                .is_none_or(|&p| class(p) == PointClass::OnBoundary)
            {
                continue;
            }
            round_faces += 1;
            for &p in inside.iter().chain(&rim) {
                assert!(
                    class(p) != PointClass::Outside,
                    "{what}: {p:?} of the round is outside the block"
                );
                // on the surface: an edge's curve is the surface's only within the body's
                // tolerance
                let uv = surface_closest_point(&kernel, &surface, p).unwrap().uvs[0];
                let on = surface.evaluate_point(&kernel, uv).unwrap();
                let off = on.distance(p);
                assert!(off <= within, "{what}: {p:?} is {off:e} off its face");
                let n = surface
                    .evaluate_normal(&kernel, uv, KnotSide::Left, KnotSide::Left)
                    .unwrap();
                // the centre is on one side of the surface; on the rail on the side both are
                // on the offset of the end face's plane
                let under = |c: solidcore::Vec3| (c.x - (15.0 - r)).abs();
                let off_side = |c: solidcore::Vec3| (block.side_distance(c.y, c.z) - r).abs();
                let (c0, c1) = (on - n * r, on + n * r);
                let c = if under(c0) + off_side(c0) <= under(c1) + off_side(c1) {
                    c0
                } else {
                    c1
                };
                assert!(
                    under(c) <= TOL,
                    "{what}: the ball at {p:?} is {:e} off the offset of the end face's plane",
                    under(c)
                );
                assert!(
                    off_side(c) <= TOL,
                    "{what}: the ball at {p:?} is {:e} off the side",
                    off_side(c)
                );
            }
        }
        assert_eq!(round_faces, 3, "{what}: the faces of the round");
        assert_eq!(made.counts().unwrap(), [12, 28, 18], "{what}");
    }

    /// The blocks are what the expected values were worked out on: their volumes and counts.
    #[test]
    fn the_blocks_with_a_cove_under_a_leaning_end_have_their_volumes_and_counts() {
        fixes();
        for (cove, volume) in [
            (4.0, 67705.178226469793),
            (6.0, 67638.421511255254),
            (7.0, 67605.632575743525),
        ] {
            for (rounded, recorded) in [(false, false), (true, false), (false, true)] {
                let b = Block {
                    cove,
                    rounded,
                    recorded,
                }
                .build();
                assert!(b.check(CheckLevel::All).unwrap().is_valid());
                assert!((b.volume(1e-12).unwrap() - volume).abs() <= 1e-8);
                assert_eq!(b.counts().unwrap(), [9, 21, 14]);
            }
        }
    }

    /// The controls: rounds whose last section's foot on the end face's plane is within half
    /// the plane's span of the face, which the solve of the planned end's sections reached
    /// before it held the plan's feet.
    #[test]
    fn a_round_under_a_leaning_end_whose_cut_ends_near_the_ridge_is_the_definition_s() {
        assert_definition(
            drawn(4.0),
            2.6,
            67675.213957368908,
            [14.11080181638587, 11.84793036624024, 21.13176290688072],
        );
        assert_definition(
            drawn(4.0),
            3.2,
            67659.232317943114,
            [14.04033509556554, 11.60382648483309, 21.2538148475843],
        );
    }

    /// A round of 4.2 beside a cove of 4: the plan's last section, a radius past the farthest
    /// point of the cut by the leaning end, has its foot on the end face's plane 12.9 above
    /// the ridge, and the plane spans 25.6 below it. The sections of a planned end were
    /// solved over the support's own parameters carried on by half their span, 12.8 here, so
    /// the foot was not found and the round was refused ("Fillet Surface Computation
    /// Failure"); before the end was planned the cove was carried on past its tangent line
    /// with S and the round left 1.11 too much.
    #[test]
    fn a_round_of_4_2_beside_a_cove_of_4_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(4.0),
            4.2,
            67624.426086714447,
            [13.91855825128111, 11.18197912186101, 21.46473852907034],
        );
    }

    /// A round of 5.6 beside a cove of 4.
    #[test]
    fn a_round_of_5_6_beside_a_cove_of_4_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(4.0),
            5.6,
            67557.617139762468,
            [13.74338144575463, 10.57514886690205, 21.76815365654981],
        );
    }

    /// A round of 5.6 beside a cove of 6 made by a round of the block's corner.
    #[test]
    fn a_round_of_5_6_beside_a_cove_of_6_made_by_a_round_is_the_definition_s() {
        assert_definition(
            Block {
                cove: 6.0,
                rounded: true,
                recorded: false,
            },
            5.6,
            67492.378484263268,
            [13.46382527220864, 11.0708394897374, 22.04817239013256],
        );
    }

    /// A round of 4.2 beside a cove of 6 drawn as an arc.
    #[test]
    fn a_round_of_4_2_beside_a_cove_of_6_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(6.0),
            4.2,
            67558.512632439752,
            [13.63143070622153, 11.65144174440733, 21.7578712627976],
        );
    }

    /// A round of 4.2 beside a cove of 7.
    #[test]
    fn a_round_of_4_2_beside_a_cove_of_7_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(7.0),
            4.2,
            67526.139605521796,
            [13.4837829419781, 11.87202569338905, 21.91151131080695],
        );
    }

    /// Larger rounds, up to near the radius at which the cut by the leaning end reaches the
    /// block's top (11.78 beside a cove of 4), where the last section's foot is farthest past
    /// the end face.
    #[test]
    fn a_round_of_9_beside_a_cove_of_4_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(4.0),
            9.0,
            67298.881942663913,
            [13.3088186899277, 9.069779322563286, 22.5208384287192],
        );
    }

    #[test]
    fn a_round_of_11_beside_a_cove_of_4_under_a_leaning_end_is_the_definition_s() {
        assert_definition(
            drawn(4.0),
            11.0,
            67076.110217657516,
            [13.05064319508524, 8.175433173890499, 22.96801150305559],
        );
    }

    /// The block read back from its record.
    const fn read_back(cove: f64) -> Block {
        Block {
            cove,
            rounded: false,
            recorded: true,
        }
    }

    /// The same rounds on the block read back from its record, as a STEP file gives it: the
    /// end face's plane then spans the face alone, 19.6 below the ridge, so the solve of the
    /// sections reached 9.8 above it and the rounds of 3.2, whose last foot is 9.83 above,
    /// were refused on the body read back while the built body took them.
    #[test]
    fn a_round_of_3_2_beside_a_cove_of_4_of_a_block_read_back_is_the_definition_s() {
        assert_definition(
            read_back(4.0),
            3.2,
            67659.232317943114,
            [14.04033509556554, 11.60382648483309, 21.2538148475843],
        );
    }

    #[test]
    fn a_round_of_3_2_beside_a_cove_of_6_of_a_block_read_back_is_the_definition_s() {
        assert_definition(
            read_back(6.0),
            3.2,
            67592.958308740026,
            [13.74480807333803, 12.04419246495565, 21.56149590252344],
        );
    }

    #[test]
    fn a_round_of_4_2_beside_a_cove_of_4_of_a_block_read_back_is_the_definition_s() {
        assert_definition(
            read_back(4.0),
            4.2,
            67624.426086714447,
            [13.91855825128111, 11.18197912186101, 21.46473852907034],
        );
    }

    #[test]
    fn a_round_of_5_6_beside_a_cove_of_7_of_a_block_read_back_is_the_definition_s() {
        assert_definition(
            read_back(7.0),
            5.6,
            67460.339926171191,
            [13.3205864172397, 11.3066963484579, 22.19417598327252],
        );
    }
}

/// Sphere R=32 cut at `y <= 18, x >= 0` joined to a tangent cylinder R=32 along `-Z` (or `+Z`
/// when `tail_sign > 0`), with an R4 convex rim round along both rim edges (producing a smooth
/// cylinder-fillet | sphere-torus seam at `z = 0`) and a concentric R30 spherical boss (`x >= 0`).
/// Along the concave boss-to-plane semicircle (`y = 18`), the rail starts inside the `y = 18`
/// plane on the tail side, crosses the smooth cylinder-fillet edge, then hops across the smooth
/// seam onto the sphere torus before terminating on the `x = 0` end plane.
fn chained_sphere_torus_boss(tail_sign: f64) -> Body {
    use solidcore_ops::make_sphere;

    let s32 = make_sphere([0.0, 0.0, 0.0], 32.0).unwrap();
    let half = make_box([0.0, -40.0, -50.0], [40.0, 58.0, 100.0]).unwrap();
    let sphere_half = boolean(s32, half, BooleanOp::Intersect).unwrap().unwrap();
    let cyl_z0 = if tail_sign < 0.0 { -40.0 } else { 0.0 };
    let cyl = make_cylinder([0.0, 0.0, cyl_z0], 32.0, 40.0).unwrap();
    let half2 = make_box([0.0, -40.0, -50.0], [40.0, 58.0, 100.0]).unwrap();
    let cyl_half = boolean(cyl, half2, BooleanOp::Intersect).unwrap().unwrap();
    let base = boolean(sphere_half, cyl_half, BooleanOp::Union)
        .unwrap()
        .unwrap();

    let rim_sphere = edge_at(
        &base,
        [
            (32.0_f64 * 32.0 - 18.0 * 18.0 - 400.0).sqrt(),
            18.0,
            -20.0 * tail_sign,
        ],
    );
    let rim_cyl = edge_at(
        &base,
        [
            (32.0_f64 * 32.0 - 18.0 * 18.0).sqrt(),
            18.0,
            20.0 * tail_sign,
        ],
    );
    blend(
        &base,
        Blend::Round,
        &[rim_sphere, rim_cyl],
        &[4.0, 4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    let s30 = make_sphere([0.0, 0.0, 0.0], 30.0).unwrap();
    let xpos = make_box([0.0, -40.0, -40.0], [40.0, 80.0, 80.0]).unwrap();
    let boss = boolean(s30, xpos, BooleanOp::Intersect).unwrap().unwrap();
    boolean(base, boss, BooleanOp::Union).unwrap().unwrap()
}

/// Multi-face chained partway tangent rollover: a concave round starts inside a planar face,
/// crosses a smooth edge onto an intermediate cylindrical round, hops across a second smooth
/// edge onto a toroidal round, and terminates cleanly on the end plane. Tested in both mirror
/// orientations so both `first` (rollover at rail start) and `last` (rollover at rail end)
/// directions are exercised and verified against each other.
#[test]
fn partway_chained_tangent_rollover_builds_both_orientations() {
    fixes();
    let neg_base = chained_sphere_torus_boss(-1.0);
    let pos_base = chained_sphere_torus_boss(1.0);
    let e_neg = edge_at(&neg_base, [24.0, 18.0, 0.0]);
    let e_pos = edge_at(&pos_base, [24.0, 18.0, 0.0]);

    let mut prev_vol = neg_base.volume(1e-6).unwrap();
    for &r in &[0.5_f64, 1.0, 2.0, 4.0] {
        let b_neg = neg_base.copy().unwrap();
        let res_neg = blend(&b_neg, Blend::Round, &[e_neg], &[r], &[], Corners::Filled).unwrap();
        let report_neg = b_neg.check(CheckLevel::All).unwrap();
        assert!(report_neg.is_valid(), "neg r={r}: {report_neg}");

        let b_pos = pos_base.copy().unwrap();
        let res_pos = blend(&b_pos, Blend::Round, &[e_pos], &[r], &[], Corners::Filled).unwrap();
        let report_pos = b_pos.check(CheckLevel::All).unwrap();
        assert!(report_pos.is_valid(), "pos r={r}: {report_pos}");

        let v_neg = b_neg.volume(1e-6).unwrap();
        let v_pos = b_pos.volume(1e-6).unwrap();
        assert!(
            v_neg > prev_vol,
            "r={r}: concave round must add volume ({v_neg} <= {prev_vol})"
        );
        assert!(
            (v_neg - v_pos).abs() < 1e-3,
            "r={r}: mirrored orientations must agree in volume ({v_neg} vs {v_pos})"
        );
        assert_eq!(
            res_neg.made.len(),
            res_pos.made.len(),
            "r={r}: mirrored orientations must produce the same blend face count"
        );
        if r >= 1.0 {
            assert!(
                res_neg.made.len() >= 3,
                "r={r}: chained 2-hop rollover must produce at least 3 faces (plane, cyl fillet, sphere torus), got {}",
                res_neg.made.len()
            );
        }
        prev_vol = v_neg;
    }
}

/// Negative control for chained partway tangent rollover: when the requested radius rolls past
/// the torus onto the concentric outer sphere where no rolling ball fits, the blend is still
/// cleanly refused as `TooLarge` rather than failing with a defect or building invalid geometry.
#[test]
fn partway_chained_tangent_rollover_refuses_too_large() {
    fixes();
    for tail_sign in [-1.0_f64, 1.0] {
        let b = chained_sphere_torus_boss(tail_sign);
        let e = edge_at(&b, [24.0, 18.0, 0.0]);
        let err = blend(&b, Blend::Round, &[e], &[50.0], &[], Corners::Filled).unwrap_err();
        assert!(
            matches!(
                err,
                Error::TooLarge {
                    kind: FitKind::Radius,
                    ..
                }
            ),
            "tail_sign={tail_sign}: expected TooLarge(Radius), got {err:?}"
        );
    }
}

/// SolidCraft #38477: a round along the foot of a wall that runs on tangentially, across the
/// upright seam x = 20, y = 0, into another wall, on a part cut off by a slanted plane just
/// before the seam, so the round's rail crosses the seam within the round's own reach of the
/// cut.
mod seam_beside_a_slanted_end {
    use super::*;
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

    /// The part's height.
    const HEIGHT: f64 = 10.0;

    /// The outline's wall on either side of the seam (20, 0), the material above it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Walls {
        /// An arc of radius 24 (centre (20, 24)) for x > 20, one of radius 40 (centre (20, 40))
        /// for x < 20.
        Arcs,
        /// The cubic Bezier (20, 0), (24, 0), (28, 1), (32, 3) for x > 20, the flat y = 0 for
        /// x < 20.
        SplineAndFlat,
    }

    /// The end angles of the two arcs, from the seam.
    const NEAR: f64 = PI / 6.0;
    const FAR: f64 = 0.4;

    const CUBIC: [[f64; 2]; 4] = [[20.0, 0.0], [24.0, 0.0], [28.0, 1.0], [32.0, 3.0]];

    /// The cubic's point, first and second derivative at `t`.
    fn cubic(t: f64) -> [[f64; 2]; 3] {
        let s = 1.0 - t;
        let at = |i: usize| {
            let [a, b, c, d] = [CUBIC[0][i], CUBIC[1][i], CUBIC[2][i], CUBIC[3][i]];
            [
                s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d,
                3.0 * (s * s * (b - a) + 2.0 * s * t * (c - b) + t * t * (d - c)),
                6.0 * (s * (c - 2.0 * b + a) + t * (d - 2.0 * c + b)),
            ]
        };
        let (x, y) = (at(0), at(1));
        [[x[0], y[0]], [x[1], y[1]], [x[2], y[2]]]
    }

    /// A piece of a wall: its point, unit normal into the material, length and curvature
    /// (positive where the wall is convex).
    struct Step {
        at: [f64; 2],
        normal: [f64; 2],
        length: f64,
        curvature: f64,
    }

    impl Walls {
        /// Both walls in `n` steps each, at the steps' middles.
        fn steps(self, n: u32) -> Vec<Step> {
            let middles = move || (0..n).map(move |i| (f64::from(i) + 0.5) / f64::from(n));
            let arc = |radius: f64, side: f64, angle: f64| {
                middles().map(move |u| {
                    let (s, c) = (det::sin(u * angle), det::cos(u * angle));
                    Step {
                        at: [20.0 + side * radius * s, radius * (1.0 - c)],
                        normal: [-side * s, c],
                        length: radius * angle / f64::from(n),
                        curvature: 1.0 / radius,
                    }
                })
            };
            match self {
                Self::Arcs => arc(24.0, 1.0, NEAR).chain(arc(40.0, -1.0, FAR)).collect(),
                Self::SplineAndFlat => middles()
                    .map(|t| {
                        let [at, d, dd] = cubic(t);
                        let speed = det::hypot(d[0], d[1]);
                        Step {
                            at,
                            normal: [-d[1] / speed, d[0] / speed],
                            length: speed / f64::from(n),
                            curvature: (d[0] * dd[1] - d[1] * dd[0]) / (speed * speed * speed),
                        }
                    })
                    .chain(middles().map(|u| Step {
                        at: [20.0 - 12.0 * u, 0.0],
                        normal: [0.0, 1.0],
                        length: 12.0 / f64::from(n),
                        curvature: 0.0,
                    }))
                    .collect(),
            }
        }

        /// A point of the wall x > 20's foot, away from its ends.
        fn pick(self) -> [f64; 3] {
            match self {
                Self::Arcs => {
                    let half = 0.5 * NEAR;
                    [
                        20.0 + 24.0 * det::sin(half),
                        24.0 * (1.0 - det::cos(half)),
                        0.0,
                    ]
                }
                Self::SplineAndFlat => {
                    let [[x, y], ..] = cubic(0.5);
                    [x, y, 0.0]
                }
            }
        }

        /// The outline 0 <= z <= [`HEIGHT`] stands on, its far end square to the wall there,
        /// cut off by the plane x + y + z = 20 + `gap`: eight faces, the foot's edge ending
        /// `gap` before the seam, measured along the plane's height on it.
        fn part(self, gap: f64) -> Body {
            let v = Vec2::new;
            let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
            let segs = match self {
                Self::Arcs => {
                    let arc = |radius: f64, start: f64, sweep: f64| Seg2::Arc {
                        center: v(20.0, radius),
                        radius,
                        start,
                        sweep,
                    };
                    let on = |radius: f64, side: f64, angle: f64| {
                        v(
                            20.0 + side * radius * det::sin(angle),
                            radius - radius * det::cos(angle),
                        )
                    };
                    let (far, near) = (on(40.0, -1.0, FAR), on(24.0, 1.0, NEAR));
                    // half way to the arc's centre
                    let inner = v(0.5 * (near.x + 20.0), 0.5 * (near.y + 24.0));
                    let back = v(far.x, inner.y);
                    vec![
                        arc(40.0, -0.5 * PI - FAR, FAR),
                        arc(24.0, -0.5 * PI, NEAR),
                        line(near, inner),
                        line(inner, back),
                        line(back, far),
                    ]
                }
                Self::SplineAndFlat => {
                    let [p0, p1, p2, p3] = CUBIC.map(|[x, y]| v(x, y));
                    let (start, back) = (v(8.0, 0.0), v(8.0, 13.0));
                    // square to the cubic's end, whose direction is (4, 2)
                    let inner = v(27.0, 13.0);
                    vec![
                        line(start, p0),
                        Seg2::Cubic { p0, p1, p2, p3 },
                        line(p3, inner),
                        line(inner, back),
                        line(back, start),
                    ]
                }
            };
            let region = |segs| Region2 {
                outer: Loop2 { segs },
                holes: vec![],
            };
            let whole = extrude_planar_regions(&Plane::XY, &[region(segs)], 0.0, HEIGHT).unwrap();
            // the plane's frame, its normal (1, 1, 1) / sqrt 3
            let (a, b) = (0.5_f64.sqrt(), (1.0_f64 / 6.0).sqrt());
            let slant = Plane {
                origin: Vec3::new(20.0 + gap, 0.0, 0.0),
                x: Vec3::new(a, -a, 0.0),
                y: Vec3::new(b, b, -2.0 * b),
            };
            let square = Region2 {
                outer: Loop2::polygon(&[
                    v(-80.0, -80.0),
                    v(80.0, -80.0),
                    v(80.0, 80.0),
                    v(-80.0, 80.0),
                ]),
                holes: vec![],
            };
            let cutter = extrude_planar_regions(&slant, &[square], -80.0, 0.0).unwrap();
            boolean(whole, cutter, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        }

        /// The material the round `r` takes off [`Self::part`], as the definition gives it.
        /// The bottom z = 0 is square to the walls, so in the section square to the wall at
        /// each of its points the round takes what lies between the foot and the quarter circle
        /// touching both: at depth `d = r (1 - sin f)` from the wall, `0 <= f <= pi / 2`, the
        /// heights up to `r (1 - cos f)`. Of these the part has the ones above the plane,
        /// `z >= 20 + gap - x - y`. A length `ds` of a wall of curvature `c` is `(1 - c d) ds`
        /// at that depth. The far end is square to the wall, so it cuts at a whole section.
        /// The midpoint sum below is within 2e-5 of the integral: halving both steps up to
        /// these moves it by less than 6e-5, of which a sum of second order has a third left.
        fn removed(self, gap: f64, r: f64) -> f64 {
            const ACROSS: u32 = 400;
            let steps = self.steps(3000);
            let df = 0.5 * PI / f64::from(ACROSS);
            let mut total = 0.0;
            for i in 0..ACROSS {
                let f = (f64::from(i) + 0.5) * df;
                let (d, top) = (r * (1.0 - det::sin(f)), r * (1.0 - det::cos(f)));
                let along: f64 = steps
                    .iter()
                    .map(|s| {
                        let (x, y) = (s.at[0] + d * s.normal[0], s.at[1] + d * s.normal[1]);
                        let from = (20.0 + gap - x - y).max(0.0);
                        (top - from).max(0.0) * (1.0 - s.curvature * d) * s.length
                    })
                    .sum();
                total += along * r * det::cos(f) * df;
            }
            total
        }

        /// The round `r`'s three vertices past the seam: its rail's crossing of the seam, `r`
        /// up; its rail's end on the wall x < 20, where the plane at height `r` leaves
        /// `x + y = 20 + gap - r`; and its other rail's end on the bottom, where the wall moved
        /// in by `r` meets `x + y = 20 + gap`. On a circle about (20, `radius`) a point `a`
        /// before the seam has `x + y = 20 + radius - rho (sin a + cos a)`, `rho` its radius.
        fn vertices(self, gap: f64, r: f64) -> [[f64; 3]; 3] {
            let (on_wall, on_bottom) = match self {
                Self::Arcs => {
                    let on = |rho: f64, sum: f64| {
                        let a = ((60.0 - sum) / (rho * 2.0_f64.sqrt())).asin() - 0.25 * PI;
                        [20.0 - rho * det::sin(a), 40.0 - rho * det::cos(a)]
                    };
                    (on(40.0, 20.0 + gap - r), on(40.0 - r, 20.0 + gap))
                }
                Self::SplineAndFlat => ([20.0 + gap - r, 0.0], [20.0 + gap - r, r]),
            };
            [
                [20.0, 0.0, r],
                [on_wall[0], on_wall[1], r],
                [on_bottom[0], on_bottom[1], 0.0],
            ]
        }
    }

    /// The part and its picked edge, reflected in y = 0 where `mirrored`
    /// (the foot's edge then runs the other way).
    fn placed(walls: Walls, gap: f64, mirrored: bool) -> (Body, usize) {
        fixes();
        let b = walls.part(gap);
        let [x, y, z] = walls.pick();
        if mirrored {
            let m = solidcore_ops::affine::reflection([0.0; 3], [0.0, 1.0, 0.0]).unwrap();
            b.transform(&m).unwrap();
        }
        let e = edge_at(&b, [x, if mirrored { -y } else { y }, z]);
        (b, e)
    }

    fn faces(b: &Body) -> usize {
        common::kernel_copy(b).1.face_list().len()
    }

    /// The cut's edge on the wall x > 20 is curved (an ellipse's arc, a spline) and ends half a
    /// unit up, at the seam. The round 0.3 ends on it: one new face. The rounds 1 and 1.5 roll
    /// over the seam, wholly before the cut: the ball's section at the seam comes nearest it at
    /// `x + y + z = 20 + (2 - sqrt 2) r`, past 20.5. They end on the wall beyond, one new face
    /// on each wall. Before the fix they failed with `CornerEdgesNotComputed`: the rail missed
    /// the short curved edge, and the end rib was computed before the roll-over had found the
    /// rail's end.
    #[test]
    fn a_round_that_rolls_over_a_seam_beside_a_curved_side_edge_ends_on_the_wall_beyond() {
        for walls in [Walls::Arcs, Walls::SplineAndFlat] {
            for (r, new_faces) in [(0.3, 1), (1.0, 2), (1.5, 2)] {
                for mirrored in [false, true] {
                    let what = format!("{walls:?} r {r} mirrored {mirrored}");
                    let (b, e) = placed(walls, 0.5, mirrored);
                    assert_eq!(faces(&b), 8, "{what}");
                    let v0 = b.volume(1e-9).unwrap();
                    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                        .unwrap_or_else(|err| panic!("{what}: {err:?}"));
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{what}: {report}");
                    assert_eq!(faces(&b), 8 + new_faces, "{what}");
                    let (taken, want) = (v0 - b.volume(1e-9).unwrap(), walls.removed(0.5, r));
                    // the round's faces within the fit tolerance 1e-5 of the ball's, over
                    // less than 13.5 by a quarter circle, and the sum's own 2e-5
                    let allowed = 1e-5 * (13.5 * 0.5 * PI * r + 2.0);
                    assert!(
                        (taken - want).abs() <= allowed,
                        "{what}: takes {taken}, not {want}"
                    );
                    if new_faces == 2 {
                        for [x, y, z] in walls.vertices(0.5, r) {
                            let at = [x, if mirrored { -y } else { y }, z];
                            let near = nearest_vertex(&b, at);
                            assert!(near <= 1e-5, "{what}: no vertex at {at:?} ({near})");
                        }
                    }
                }
            }
        }
    }

    /// The same part cut through the foot's own end of the seam: the wall x > 20 meets the cut
    /// in that vertex only, and no edge of it is there for the round to end on. That end is not
    /// built: the round is refused at every size, and the part is left as it was.
    #[test]
    fn a_round_whose_edge_ends_where_the_seam_meets_the_slanted_end_is_refused_part_unchanged() {
        for walls in [Walls::Arcs, Walls::SplineAndFlat] {
            for r in [0.3, 1.0] {
                let (b, e) = placed(walls, 0.0, false);
                let (v0, n) = (b.volume(1e-9).unwrap(), faces(&b));
                let got = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
                assert!(
                    matches!(got, Err(Error::BlendFailed { status: 1001, .. })),
                    "{walls:?} r {r}: {:?}",
                    got.err()
                );
                assert_eq!(b.volume(1e-9).unwrap().to_bits(), v0.to_bits());
                assert_eq!(faces(&b), n);
            }
        }
    }
}

/// #41502: a concave round of radius 9 at the foot of a 6 mm low wall whose face is split along
/// its length (once at z = 4.2, or twice at z = 2.0 and z = 4.2) rolls onto the wall's sharp top
/// rim at z = 6.0 just like the unsplit wall (56871.430156 mm³), and a smaller round (r = 5.0)
/// lands cleanly on the upper split piece (56320 + 40 * (25 - 25 pi / 4) mm³). Also covers splits
/// in the floor (single, double, near the rolled contact, and combined with a wall split).
#[test]
fn a_round_at_a_split_low_wall_s_foot_rolls_onto_its_sharp_top_rim() {
    use solidcore_ops::split::{split_faces, Tool};
    use solidcore_record::brep::Surface as RecordSurface;

    let make_part = || {
        fixes();
        let base = make_box([0.0, -60.0, -20.0], [40.0, 68.0, 20.0]).unwrap();
        let wall = make_box([0.0, 0.0, -20.0], [40.0, 8.0, 26.0]).unwrap();
        boolean(base, wall, BooleanOp::Union).unwrap().unwrap()
    };
    let split_wall = |b: &Body, z: f64| -> Body {
        let (record, order) = b.to_record().unwrap();
        // find the wall face at y = 0 spanning z in record index order
        let wall_face = {
            let mut k = solidcore::Kernel::default();
            let (brep, rec_order) =
                solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
            rec_order
                .faces
                .iter()
                .position(|&fid| {
                    let bb = solidcore::query::api_queries::face_bounding_box(&k, &brep, fid, true)
                        .unwrap();
                    bb.max().y.abs() < 1e-6
                        && bb.min().y.abs() < 1e-6
                        && bb.min().z <= z - 1e-6
                        && bb.max().z >= z + 1e-6
                })
                .expect("wall face spanning z")
        };
        let tool = Tool {
            surface: RecordSurface::Plane {
                origin: [0.0, 0.0, z],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[-100.0, 100.0]; 2],
        };
        split_faces(b, &order, &[wall_face], &[tool])
            .unwrap()
            .expect("split_faces splits the wall")
            .0
    };

    // Analytic closed-form volume for r = 9 on wall height h = 6 (length 40):
    // base+wall = 40*68*20 + 40*8*6 = 56320;
    // circle of radius 9 tangent to z = 0 and passing through (0, 6) has centre (-sqrt(72), 9):
    // added section = sqrt(72)*9 - 0.5*81*acos(1/3) - 0.5*sqrt(72)*3
    let r = 9.0_f64;
    let h = 6.0_f64;
    let yc = (r * r - (r - h) * (r - h)).sqrt();
    let expected_r9 =
        56_320.0 + 40.0 * (yc * r - 0.5 * r * r * ((r - h) / r).acos() - 0.5 * yc * (r - h));
    assert!((expected_r9 - 56_871.430_156).abs() < 1e-5, "{expected_r9}");

    // Analytic closed-form volume for r = 5 on wall height h = 6 (full quarter circle):
    let expected_r5 = 56_320.0 + 40.0 * (25.0 - 25.0 * PI / 4.0);

    for (label, splits) in [
        ("unsplit", &[][..]),
        ("split-4.2", &[4.2][..]),
        ("split-2.0-and-4.2", &[2.0, 4.2][..]),
    ] {
        for (radius, expected) in [(9.0, expected_r9), (5.0, expected_r5)] {
            let mut b = make_part();
            for &z in splits {
                b = split_wall(&b, z);
            }
            let e = edge_at(&b, [2.0, 0.0, 0.0]);
            blend(&b, Blend::Round, &[e], &[radius], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{label} r={radius}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label} r={radius}: {report}");
            let vol = b.volume(1e-10).unwrap();
            assert!(
                (vol - expected).abs() < 1e-5,
                "{label} r={radius}: volume {vol}, expected {expected}"
            );
        }
    }

    // Floor splits on the exact 40×50×20 base + 40×10×26 wall part (6 mm wall, 9 mm round; exact
    // rolled volume = 42400 + 40 * (7.5 * sqrt(72) - 40.5 * acos(1/3)) = 42951.430156 mm³):
    // unsplit, wall split, single floor split, double floor split (main refused), combined
    // floor+wall split, and floor split at y = -8.7 (between rolled 8.485 and unrolled 9.0).
    let make_floor_part = || {
        fixes();
        let base = make_box([0.0, -40.0, -20.0], [40.0, 50.0, 20.0]).unwrap();
        let wall = make_box([0.0, 0.0, -20.0], [40.0, 10.0, 26.0]).unwrap();
        boolean(base, wall, BooleanOp::Union).unwrap().unwrap()
    };
    let split_floor = |b: &Body, y: f64| -> Body {
        let (record, order) = b.to_record().unwrap();
        let floor_face = {
            let mut k = solidcore::Kernel::default();
            let (brep, rec_order) =
                solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
            rec_order
                .faces
                .iter()
                .position(|&fid| {
                    let bb = solidcore::query::api_queries::face_bounding_box(&k, &brep, fid, true)
                        .unwrap();
                    bb.max().z.abs() < 1e-6
                        && bb.min().z.abs() < 1e-6
                        && bb.min().y <= y - 1e-6
                        && bb.max().y >= y + 1e-6
                })
                .expect("floor face spanning y")
        };
        let tool = Tool {
            surface: RecordSurface::Plane {
                origin: [0.0, y, 0.0],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 0.0, 1.0],
            },
            domain: [[-100.0, 100.0]; 2],
        };
        split_faces(b, &order, &[floor_face], &[tool])
            .unwrap()
            .expect("split_faces splits the floor")
            .0
    };
    let expected_floor_r9 =
        42_400.0 + 40.0 * (7.5 * 72.0_f64.sqrt() - 40.5 * (1.0 / 3.0_f64).acos());
    let expected_floor_r5 = 42_400.0 + 40.0 * (25.0 - 25.0 * PI / 4.0);
    let floor_cases: &[(&str, &[f64], &[f64])] = &[
        ("unsplit", &[], &[]),
        ("wall split at z=4", &[], &[4.0]),
        ("floor split at y=-4", &[-4.0], &[]),
        ("floor splits at y=-2 and y=-5", &[-2.0, -5.0], &[]),
        ("floor split at y=-4 and wall split at z=4", &[-4.0], &[4.0]),
        (
            "floor split at y=-8.7 (between rolled and unrolled contact)",
            &[-8.7],
            &[],
        ),
    ];
    for &(label, floor_ys, wall_zs) in floor_cases {
        for (radius, expected_floor_vol) in [(9.0, expected_floor_r9), (5.0, expected_floor_r5)] {
            let mut b = make_floor_part();
            for &y in floor_ys {
                b = split_floor(&b, y);
            }
            for &z in wall_zs {
                b = split_wall(&b, z);
            }
            let e = edge_at(&b, [3.0, 0.0, 0.0]);
            blend(&b, Blend::Round, &[e], &[radius], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{label} r={radius}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label} r={radius}: {report}");
            let vol = b.volume(1e-10).unwrap();
            assert!(
                (vol - expected_floor_vol).abs() < 1e-3,
                "{label} r={radius}: volume {vol}, expected {expected_floor_vol}"
            );
        }
    }

    // Two floor splits where the second split sits right beside where the rolled 9 mm fillet
    // ends on the floor (y = -sqrt(72) ≈ -8.4853): every split clear of the tolerance zone
    // builds the exact rolled volume (no 123.532 mm³ ledge).
    for second_y in [
        -8.1853, -8.3853, -8.4353, -8.4553, -8.4653, -8.4753, -8.4848, -8.4858, -8.4953, -8.5253,
        -8.5553, -8.5853, -8.9485,
    ] {
        let mut b = make_floor_part();
        b = split_floor(&b, -2.0);
        b = split_floor(&b, second_y);
        let e = edge_at(&b, [3.0, 0.0, 0.0]);
        blend(&b, Blend::Round, &[e], &[9.0], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("second_y={second_y}: {err:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "second_y={second_y}: {report}");
        let vol = b.volume(1e-10).unwrap();
        assert!(
            (vol - expected_floor_r9).abs() < 1e-3,
            "second_y={second_y}: volume {vol}, expected {expected_floor_r9}"
        );
    }
    // At r = 5 (fits on the 6 mm wall) the same (-2.0, -8.4953) double floor split still builds.
    let mut b = make_floor_part();
    b = split_floor(&b, -2.0);
    b = split_floor(&b, -8.4953);
    let e = edge_at(&b, [3.0, 0.0, 0.0]);
    blend(&b, Blend::Round, &[e], &[5.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let vol = b.volume(1e-10).unwrap();
    assert!(
        (vol - expected_floor_r5).abs() < 1e-3,
        "r=5 (-2.0, -8.4953): volume {vol}, expected {expected_floor_r5}"
    );

    // Floor split directly on (or within the tolerance band of) the line y = -sqrt(r^2 - (r - h)^2)
    // where the rolled fillet ends: all 6 sizes x single/double/triple splits and sub-0.0001 mm
    // offsets build the exact rolled solid cleanly without falling back to a flat ledge.
    let make_sized_floor_part = |h: f64| {
        fixes();
        let base = make_box([0.0, -40.0, -20.0], [40.0, 50.0, 20.0]).unwrap();
        let wall = make_box([0.0, 0.0, -20.0], [40.0, 10.0, 20.0 + h]).unwrap();
        boolean(base, wall, BooleanOp::Union).unwrap().unwrap()
    };
    let expected_sized = |h: f64, r: f64| -> f64 {
        let base_vol = 40.0 * 50.0 * 20.0 + 40.0 * 10.0 * h;
        let d = (r * r - (r - h) * (r - h)).sqrt();
        let added = 40.0 * (d * r - 0.5 * r * r * ((r - h) / r).acos() - 0.5 * d * (r - h));
        base_vol + added
    };
    for &(h, r) in &[
        (2.0_f64, 5.0_f64),
        (1.0, 5.0),
        (4.0, 10.0),
        (8.0, 13.0),
        (10.0, 25.0),
        (6.0, 9.0),
    ] {
        let d = (r * r - (r - h) * (r - h)).sqrt();
        let want = expected_sized(h, r);
        for (tag, ys) in [
            ("single-on-line", vec![-d]),
            ("double-on-line", vec![-0.5 * d, -d]),
            ("triple-on-line", vec![-d / 3.0, -2.0 * d / 3.0, -d]),
            ("double-past-1mm", vec![-0.5 * d, -d - 1.0]),
        ] {
            let mut b = make_sized_floor_part(h);
            for &y in &ys {
                b = split_floor(&b, y);
            }
            let e = edge_at(&b, [3.0, 0.0, 0.0]);
            let res = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
            match res {
                Ok(_) => {
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "h={h} r={r} {tag}: {report}");
                    let vol = b.volume(1e-10).unwrap();
                    assert!(
                        (vol - want).abs() < 1e-3,
                        "h={h} r={r} {tag}: vol={vol:.6} want={want:.6}"
                    );
                }
                Err(err) => panic!("h={h} r={r} {tag}: refused {err:?}"),
            }
        }
    }
    // Offset sweep around the exact rolled end line (-4.0 for h=2, r=5; -sqrt(72) for h=6, r=9).
    for &(h, r) in &[(2.0_f64, 5.0_f64), (6.0, 9.0)] {
        let d = (r * r - (r - h) * (r - h)).sqrt();
        let want = expected_sized(h, r);
        for dy in [
            -1e-3_f64, -1e-4, -7e-5, -5e-5, -4e-5, -2e-5, -1e-5, -5e-6, -1e-6, 0.0, 1e-6, 5e-6,
            1e-5, 2e-5, 4e-5, 1e-4, 1e-3,
        ] {
            let mut b = make_sized_floor_part(h);
            b = split_floor(&b, -0.5 * d);
            b = split_floor(&b, -d + dy);
            let e = edge_at(&b, [3.0, 0.0, 0.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("h={h} r={r} dy={dy}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "h={h} r={r} dy={dy}: {report}");
            let vol = b.volume(1e-10).unwrap();
            assert!(
                (vol - want).abs() < 1e-3,
                "h={h} r={r} dy={dy}: vol={vol:.6} want={want:.6}"
            );
        }
    }
}

/// #41569 / #43742: a 35 mm round at the foot of a 34 mm rib beside a slot 25 mm away (wall split
/// at 10 mm) stops at the slot's near edge (6,647.72 mm³) instead of running out over the slot,
/// and with the floor also split at 15 mm either stops at the slot's near edge or refuses cleanly.
#[test]
fn a_foot_round_beside_a_slot_with_split_wall_or_floor_stops_at_the_slot() {
    use solidcore_ops::split::{split_faces, Tool};
    use solidcore_record::brep::Surface as RecordSurface;
    fixes();

    let bar = |y: f64, depth: f64, [x0, x1]: [f64; 2], [z0, z1]: [f64; 2]| {
        let at = [[x0, z0], [x1, z0], [x1, z1], [x0, z1]].map(|[x, z]| [x, y, z]);
        let profile: Vec<Curve> = at
            .iter()
            .zip(at.iter().cycle().skip(1))
            .map(|(&start, &end)| Curve::Line { start, end })
            .collect();
        extrude(
            &profile,
            [0.0, -1.0, 0.0],
            depth,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };

    let split_face_matching = |b: &Body,
                               pred: &dyn Fn(f64, f64, f64, f64, f64, f64) -> bool,
                               origin: [f64; 3],
                               u_axis: [f64; 3],
                               v_axis: [f64; 3]|
     -> Body {
        let (record, order) = b.to_record().unwrap();
        let face_idx = {
            let mut k = solidcore::Kernel::default();
            let (brep, rec_order) =
                solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
            rec_order
                .faces
                .iter()
                .position(|&fid| {
                    let bb = solidcore::query::api_queries::face_bounding_box(&k, &brep, fid, true)
                        .unwrap();
                    pred(
                        bb.min().x,
                        bb.max().x,
                        bb.min().y,
                        bb.max().y,
                        bb.min().z,
                        bb.max().z,
                    )
                })
                .expect("face to split")
        };
        let tool = Tool {
            surface: RecordSurface::Plane {
                origin,
                u_axis,
                v_axis,
            },
            domain: [[-300.0, 300.0], [-300.0, 300.0]],
        };
        split_faces(b, &order, &[face_idx], &[tool])
            .unwrap()
            .unwrap()
            .0
    };

    let build = |rib_h: f64, split_wall: Option<f64>, split_floor: Option<f64>| {
        let mut b = bar(0.0, 120.0, [-200.0, 200.0], [0.0, 90.0]);
        for slot in [[25.0, 69.0], [-109.0, -65.0]] {
            b = boolean(b, bar(30.0, 80.0, slot, [-10.0, 60.0]), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let rib = bar(rib_h, rib_h + 5.0, [-40.0, 0.0], [20.0, 50.0]);
        b = boolean(b, rib, BooleanOp::Union).unwrap().unwrap();
        if let Some(sy) = split_wall {
            b = split_face_matching(
                &b,
                &|x0, x1, y0, y1, z0, z1| {
                    x0.abs() < 1e-6
                        && x1.abs() < 1e-6
                        && y0 <= sy - 1e-6
                        && y1 >= sy + 1e-6
                        && z0 <= 35.0
                        && z1 >= 35.0
                },
                [0.0, sy, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            );
        }
        if let Some(sx) = split_floor {
            b = split_face_matching(
                &b,
                &|x0, x1, y0, y1, z0, z1| {
                    y0.abs() < 1e-6
                        && y1.abs() < 1e-6
                        && x0 <= sx - 1e-6
                        && x1 >= sx + 1e-6
                        && z0 <= 35.0
                        && z1 >= 35.0
                },
                [sx, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            );
        }
        b
    };

    let (wall, r) = (25.0_f64, 35.0_f64);
    let past = r - wall;
    let up = (r * r - past * past).sqrt();
    let disc = 0.5 * (r * r * (PI / 2.0 - det::asin(past / r)) - past * up);
    let want = 30.0 * (wall * up - disc);

    // 34 mm rib (lower than r = 35, but taller than up = 33.541) and 80 mm rib, wall split at
    // 10 mm, floor whole: must roll onto the slot's near edge and onto the upper split piece of
    // the rib wall (exact 6,647.7227 mm³).
    for rib_h in [34.0, 80.0] {
        let b = build(rib_h, Some(10.0), None);
        let before = b.volume(1e-10).unwrap();
        let foot = edge_at(&b, [0.0, 0.0, 35.0]);
        blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("rib_h={rib_h} wall10 whole_floor: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "rib_h={rib_h}: {report}");
        let added = b.volume(1e-10).unwrap() - before;
        assert!(
            (added - want).abs() < 1e-3,
            "rib_h={rib_h} wall10 whole_floor: added={added:.4} want={want:.4}"
        );
    }
    // 20 mm rib (shorter than up = 33.541) with wall split at 10 mm: no round fits cleanly on
    // the slot edge without exceeding the rib's top, so it must be refused.
    for sf in [None, Some(15.0)] {
        let b = build(20.0, Some(10.0), sf);
        let foot = edge_at(&b, [0.0, 0.0, 35.0]);
        let res = blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled);
        assert!(res.is_err(), "rib20 wall10 floor={sf:?}: {res:?}");
    }
}

/// SolidCraft #42356: a rib on a block's side, 1 from a slot that is closed at its top, the block
/// going on above both. Wider than half the way from the rib to the slot's far side, the round's
/// ball can rest on either rim of the slot. It rests on the near one: resting on the far one was
/// tried first, and the round was then refused (in the app it ran on over the near rim). The
/// added section is the strip's, up to the ball that touches the rib and passes through the near
/// rim, as below that size. The slot on either side of the rib, so that the rims are listed in
/// both orders.
#[test]
fn a_rib_foot_beside_a_closed_slot_rests_on_its_near_rim_where_the_far_one_is_in_reach() {
    fixes();
    let top = 10.0;
    for (width, slot_top, r) in [
        (4.0, 12.0, 2.5),
        (4.0, 12.0, 2.501),
        (4.0, 12.0, 3.0),
        (4.0, 10.1, 3.0),
        (2.0, 12.0, 1.75),
    ] {
        for side in [1.0, -1.0] {
            let what = format!("slot {width} wide to {slot_top} on side {side}, r {r}");
            let block = make_box([-20.0, -20.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
            let from = if side > 0.0 { 4.0 } else { -4.0 - width };
            let slot = make_box([from, -5.0, -1.0], [width, 6.0, slot_top + 1.0]).unwrap();
            let cut = boolean(block, slot, BooleanOp::Subtract).unwrap().unwrap();
            let rib = make_box([-3.0, -1.0, 0.0], [6.0, 6.0, top]).unwrap();
            let b = boolean(cut, rib, BooleanOp::Union).unwrap().unwrap();
            let v0 = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [3.0 * side, 0.0, 0.5 * top]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            // the ball's centre is r from the rib and r from the near rim, 1 from the rib: the
            // strip times the centre's height, less the ball's part over the strip
            let u: f64 = r - 1.0;
            let h = (r * r - u * u).sqrt();
            let under = 0.25 * PI * r * r - 0.5 * (u * h + r * r * det::asin(u / r));
            let want = top * (h - under);
            let added = b.volume(1e-9).unwrap() - v0;
            assert!(
                (added - want).abs() < 1e-6,
                "{what}: adds {added}, not {want}"
            );
        }
    }
}

/// The radius of the round between the pocket's floor and its long side ([`strip_part`]).
const POCKET_R: f64 = 10.0;

/// How deep the pocket is ([`strip_part`]).
const POCKET_DEPTH: f64 = 6.0;

/// SolidCraft #40562: a pocket [`POCKET_DEPTH`] deep, its floor and long side joined by a round of
/// [`POCKET_R`] and the floor flat for 1 mm between that round and the end wall x = 13; or, where
/// `pad`, the raised part that fills it. With it, its three edges at the corner (13, 2, 4): the
/// foot of the back wall z = 4 along the flat and along the round, the end wall's foot, and the
/// end wall's edge at the back wall.
fn strip_part(pad: bool) -> (Body, Vec<usize>) {
    let r = POCKET_R;
    let top = 4.0 + POCKET_DEPTH;
    let block = || make_box([0.0; 3], [16.0, 12.0, top]).unwrap();
    let slot = make_box([2.0, 2.0, 0.0], [11.0, 10.0, top]).unwrap();
    let b = boolean(block(), slot, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e = edge_at(&b, [2.0, 2.0, 7.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let back = make_box([2.0, 2.0, 0.0], [11.0, 10.0, 4.0]).unwrap();
    let mut b = boolean(b, back, BooleanOp::Union).unwrap().unwrap();
    if pad {
        b = boolean(block(), b, BooleanOp::Subtract).unwrap().unwrap();
    }
    let along = (2.0 + r) - r * det::cos(PI / 4.0);
    let edges = [
        [12.5, 2.0, 4.0],
        [along, along, 4.0],
        [13.0, 2.0, 7.0],
        [13.0, 7.0, 4.0],
    ]
    .map(|p| edge_at(&b, p));
    (b, edges.to_vec())
}

/// The volume rounds of radius `r` on all of [`strip_part`]'s edges take up: the pocket less what
/// a ball of that radius reaches in it. Moved in by `r`, the pocket's section has an area `A`
/// and, away from its open sides, an outline of length `L`: the quarter circle of radius
/// `q = R - r`, cut short where the end wall moved in crosses it, and the straight runs. The ball
/// reaches that moved out again by `p`, an area `A + L p + pi p^2 / 2`, with `p = r` higher than
/// `r` over the back wall and `p = sqrt(2 r z - z^2)` at the height `z` below that.
fn strip_rounds(r: f64) -> f64 {
    let (big, w, h) = (POCKET_R, 1.0, POCKET_DEPTH);
    let q = big - r;
    let e = w - r;
    let (area, outline) = if e >= 0.0 {
        (PI * q * q / 4.0 + q * e, PI * q / 2.0 + e + q)
    } else {
        let reach = (q * q - e * e).sqrt();
        let turn = det::asin(e / q);
        (
            0.5 * (e * reach + q * q * turn) + PI * q * q / 4.0,
            q * (PI / 2.0 + turn) + reach,
        )
    };
    let straight = (area + outline * r + PI * r * r / 2.0) * (h - r);
    let rounded = area * r + outline * PI * r * r / 4.0 + PI * r * r * r / 3.0;
    let pocket = (big + w) * big - (1.0 - PI / 4.0) * big * big;
    pocket * h - straight - rounded
}

/// SolidCraft #40562: the end wall's round rolls right across the flat, whose own short edge is
/// rounded too, from the radius of the flat's width up. Refused before at every such radius
/// (`trim_leaks` at 1, "no corner" past it), each round alone built. A radius short of the flat's
/// far edge built before and is the control. On the raised part the edges are convex and the same
/// volume comes off.
#[test]
fn a_corner_s_rounds_past_a_flat_strip_build() {
    fixes();
    for pad in [false, true] {
        for r in [0.99, 1.0, 1.001, 1.2, 1.5, 2.0, 3.0] {
            let (b, edges) = strip_part(pad);
            let before = b.volume(1e-10).unwrap();
            blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("pad {pad} r {r}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "pad {pad} r {r}: {report}");
            let took = (b.volume(1e-10).unwrap() - before).abs();
            let expected = strip_rounds(r);
            assert!(
                (took - expected).abs() < 1e-6,
                "pad {pad} r {r}: {took}, expected {expected}"
            );
        }
    }
}

/// [`a_corner_s_rounds_past_a_flat_strip_build`] with the end wall's edge at the back wall left
/// sharp, and with the part turned, far from the origin and 0.01 or 10 times the size.
#[test]
fn a_corner_s_rounds_past_a_flat_strip_build_wherever_the_part_is() {
    fixes();
    let (b, edges) = strip_part(false);
    let before = b.volume(1e-10).unwrap();
    let edges_of_two = &edges[..3];
    blend(&b, Blend::Round, edges_of_two, &[1.5], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let two = b.volume(1e-10).unwrap() - before;
    // the end wall's edge takes the round's section, and gives back the corner's
    assert!(two > 0.0 && two < strip_rounds(1.5), "{two}");
    let (s, c) = det::sin_cos(0.7);
    for (size, far) in [(1.0, 4000.0), (0.01, 0.0), (10.0, 0.0)] {
        let (b, edges) = strip_part(false);
        b.transform(&[
            [size * c, size * s, 0.0, 0.0],
            [-size * s, size * c, 0.0, 0.0],
            [0.0, 0.0, size, 0.0],
            [far, -far, 0.5 * far, 1.0],
        ])
        .unwrap();
        let before = b.volume(1e-11).unwrap();
        let r = 1.5 * size;
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("size {size} far {far}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let took = (b.volume(1e-11).unwrap() - before) / (size * size * size);
        let expected = strip_rounds(1.5);
        assert!(
            (took - expected).abs() < 1e-5,
            "size {size} far {far}: {took}, expected {expected}"
        );
    }
}

/// SolidCraft #40562 where the flat runs on into a rim's round, which curves away from the ball:
/// a wall x = 0 on a flat 1 mm wide, the rim's round of radius 1.5 beyond it, a back wall z = 4
/// behind both. The flat does not matter once the wall's round has rolled off it, so the volume
/// is that of the part drawn without it, the rim's round carried on down to the wall.
#[test]
fn a_corner_s_rounds_past_a_flat_strip_onto_a_rim_s_round_build() {
    fixes();
    let (w, rim) = (1.0_f64, 1.5_f64);
    let part = |flat: bool| {
        let union = |a, b| boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        };
        // where the round carried on meets the wall, and how far round that is
        let drop = rim - (rim * rim - w * w).sqrt();
        let from = if flat { 0.0 } else { det::asin(w / rim) };
        let start = if flat { [-w, 0.0] } else { [0.0, -drop] };
        let foot = [0.0, if flat { 0.0 } else { -drop }];
        let mut profile = vec![Curve::Arc {
            center: [-w, -rim, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [det::sin(from), det::cos(from), 0.0],
            radius: rim,
            start: 0.0,
            end: PI / 2.0 + from,
        }];
        profile.extend([
            line([-w - rim, -rim], [-w - rim, -8.0]),
            line([-w - rim, -8.0], [5.0, -8.0]),
            line([5.0, -8.0], [5.0, 20.0]),
            line([5.0, 20.0], [0.0, 20.0]),
            line([0.0, 20.0], foot),
        ]);
        if flat {
            profile.push(line(foot, start));
        }
        let front = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let back = make_box([-20.0, -8.0, 0.0], [25.0, 28.0, 4.0]).unwrap();
        (union(front, back), foot[1])
    };
    for r in [1.0, 1.2, 2.0] {
        let volume = |flat: bool| {
            let (b, foot) = part(flat);
            let t = PI / 4.0;
            let mut at = vec![
                [0.0, foot, 12.0],
                [0.0, 6.0, 4.0],
                [-w - rim * det::sin(t), -rim + rim * det::cos(t), 4.0],
                [-w - rim, -4.0, 4.0],
            ];
            if flat {
                at.push([-0.5 * w, 0.0, 4.0]);
            }
            let edges: Vec<usize> = at.into_iter().map(|p| edge_at(&b, p)).collect();
            blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("r {r} flat {flat}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            b.volume(1e-10).unwrap()
        };
        let (with, without) = (volume(true), volume(false));
        assert!((with - without).abs() < 1e-5, "r {r}: {with}, {without}");
    }
}

/// [`strip_part`]'s rounds are of one size or of one for each edge: a list of any other length is
/// refused as an argument, equal sizes or not, and the body is left as it was.
#[test]
fn a_corner_s_rounds_past_a_flat_strip_take_one_size_or_one_an_edge() {
    fixes();
    for count in [0, 2, 3, 5] {
        let (b, edges) = strip_part(false);
        let before = b.volume(1e-10).unwrap();
        let sizes = vec![1.5; count];
        let refused = blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled);
        assert!(
            matches!(refused, Err(Error::Argument)),
            "{count} sizes: {refused:?}"
        );
        assert_eq!(b.volume(1e-10).unwrap().to_bits(), before.to_bits());
    }
    let (b, edges) = strip_part(false);
    let before = b.volume(1e-10).unwrap();
    blend(&b, Blend::Round, &edges, &[1.5; 4], &[], Corners::Filled).unwrap();
    let took = b.volume(1e-10).unwrap() - before;
    assert!((took - strip_rounds(1.5)).abs() < 1e-6, "{took}");
}

/// [`strip_part`]'s rounds on both sides of the radius that just reaches the flat's far edge,
/// where the strip is taken out: one volume runs through it.
#[test]
fn a_corner_s_rounds_past_a_flat_strip_run_on_through_its_width() {
    fixes();
    for off in [-1e-3, -1e-4, -1e-6, 0.0, 1e-6, 1e-4, 1e-3] {
        let r = 1.0 + off;
        let (b, edges) = strip_part(false);
        let before = b.volume(1e-10).unwrap();
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let took = b.volume(1e-10).unwrap() - before;
        assert!((took - strip_rounds(r)).abs() < 1e-6, "r {r}: {took}");
    }
}

// ---- A boss on a curved face whose rounded foot the ball rolls over onto ----

/// The ball of [`rim_past_a_leg`], the height its flat is at, and the leg's radius and the height
/// of its axis.
const BALL: f64 = 20.0;
const FLAT: f64 = 8.0;
const LEG: f64 = 3.5;
const AXIS: f64 = 3.5;

/// A ball cut flat at z = 8, a leg on its side below the flat, `turn` degrees about z from y,
/// their joint rounded by `foot` (left sharp at 0), then the flat's rim by `rim`: what the rim's
/// round takes off.
fn rim_past_a_leg(turn: f64, foot: f64, rim: f64) -> Result<f64, Error> {
    let a = turn * PI / 180.0;
    let (sin, cos) = (det::sin(a), det::cos(a));
    let turned = |x: f64, y: f64, z: f64| [x * cos - y * sin, x * sin + y * cos, z];
    let above = make_box([-20.0, -20.0, FLAT], [40.0, 40.0, 20.0])?;
    let ball = boolean(make_sphere([0.0; 3], BALL)?, above, BooleanOp::Subtract)?.unwrap();
    let leg = make_cylinder([0.0, 0.0, 16.0], LEG, 16.0)?;
    // its axis from z to y, at z = AXIS, then turned (a point is a row)
    leg.transform(&[
        [cos, sin, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [-sin, cos, 0.0, 0.0],
        [0.0, 0.0, AXIS, 1.0],
    ])?;
    let b = boolean(ball, leg, BooleanOp::Union)?.unwrap();
    if foot > 0.0 {
        let joint = edge_at(&b, turned(0.0, (BALL * BALL - 49.0).sqrt(), 7.0));
        blend(&b, Blend::Round, &[joint], &[foot], &[], Corners::Filled)?;
    }
    let before = b.volume(1e-9)?;
    let c = (BALL * BALL - FLAT * FLAT).sqrt();
    let edge = edge_at(&b, turned(0.6 * c, -0.8 * c, FLAT));
    blend(&b, Blend::Round, &[edge], &[rim], &[], Corners::Filled)?;
    let report = b.check(CheckLevel::All)?;
    assert!(report.is_valid(), "foot {foot} rim {rim}: {report}");
    Ok(before - b.volume(1e-9)?)
}

/// The foot's round is the ball of radius `foot` rolled round the leg outside both: its centre
/// is `BALL + foot` from the big ball's and `LEG + foot` from the leg's axis. The point of that
/// path at the angle `a` about the axis.
fn foot_centre(foot: f64, a: f64) -> solidcore::Point3 {
    let (x, z) = (
        (LEG + foot) * det::sin(a),
        AXIS + (LEG + foot) * det::cos(a),
    );
    let far = BALL + foot;
    solidcore::Point3::new(x, (far * far - x * x - z * z).sqrt(), z)
}

/// The nearest point of [`foot_centre`]'s path to `c`: the best of 48, then by golden section.
fn nearest_foot_centre(foot: f64, c: solidcore::Point3) -> solidcore::Point3 {
    let away = |a: f64| foot_centre(foot, a).distance(c);
    let step = 2.0 * PI / 48.0;
    let best = (0..48)
        .map(|i| f64::from(i) * step)
        .min_by(|a, b| away(*a).total_cmp(&away(*b)))
        .unwrap();
    let (mut lo, mut hi) = (best - step, best + step);
    let golden = (5.0f64.sqrt() - 1.0) / 2.0;
    for _ in 0..44 {
        let (a, b) = (hi - golden * (hi - lo), lo + golden * (hi - lo));
        if away(a) < away(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    foot_centre(foot, (lo + hi) / 2.0)
}

/// Whether `p` is seen from the big ball's centre within the path of [`foot_centre`]: there the
/// side beside the flat is the foot's round and not the ball.
fn over_the_foot(foot: f64, p: solidcore::Point3) -> bool {
    let u = (p - solidcore::Point3::ZERO) * ((BALL + foot) / p.distance(solidcore::Point3::ZERO));
    let up = u.z - AXIS;
    u.y > 0.0 && u.x * u.x + up * up < (LEG + foot) * (LEG + foot)
}

/// What [`rim_past_a_leg`]'s round takes off, by integration, from the definition of a rolling
/// ball and nothing of the kernel's.
///
/// The ball of radius `rim` touches the flat from below, so its centre runs at z = 8 - rim; it
/// touches the big ball where the centre is `BALL - rim` from the ball's, and the foot's round
/// where it is `foot + rim` from that round's own path. In the upright plane through the centre
/// and its contact, what is taken lies between the ball and the side, from the contact up to
/// the flat. Along the path a section of area A whose first moment about the centre is M takes
/// A ds + M da, da the turn of that plane (Pappus). Each section is integrated by six Gauss
/// points in the angle on the ball.
fn taken_past_a_leg(foot: f64, rim: f64) -> f64 {
    const GAUSS: [(f64, f64); 3] = [
        (0.932_469_514_203_152_1, 0.171_324_492_379_170_4),
        (0.661_209_386_466_264_5, 0.360_761_573_048_138_6),
        (0.238_619_186_083_196_9, 0.467_913_934_572_691_0),
    ];
    let level = FLAT - rim;
    let bisect = |mut lo: f64, mut hi: f64, inside: &dyn Fn(f64) -> bool| {
        while inside(hi) {
            hi += 0.05 * rim;
        }
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if inside(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    };
    // the centre at the angle t from +y, the way out of the material there, A and M
    let section = |t: f64| {
        let at = |q: f64| solidcore::Point3::new(q * det::sin(t), q * det::cos(t), level);
        let on_ball = ((BALL - rim) * (BALL - rim) - level * level).sqrt();
        let on_foot = over_the_foot(foot, at(on_ball));
        let c = if on_foot {
            at(bisect(on_ball, on_ball + 0.01, &|q| {
                nearest_foot_centre(foot, at(q)).distance(at(q)) > foot + rim
            }))
        } else {
            at(on_ball)
        };
        let to_contact = if on_foot {
            (nearest_foot_centre(foot, c) - c) * (1.0 / (foot + rim))
        } else {
            (c - solidcore::Point3::ZERO) * (1.0 / (BALL - rim))
        };
        let level_part = (to_contact.x * to_contact.x + to_contact.y * to_contact.y).sqrt();
        let out = solidcore::Vec3::new(to_contact.x / level_part, to_contact.y / level_part, 0.0);
        let low = det::asin(to_contact.z);
        let half = (PI / 2.0 - low) / 2.0;
        let (mut area, mut moment) = (0.0, 0.0);
        for (x, weight) in GAUSS.iter().flat_map(|&(x, w)| [(x, w), (-x, w)]) {
            let g = low + half * (x + 1.0);
            let (up, ball) = (rim * det::sin(g), rim * det::cos(g));
            let side = bisect(ball, ball + 0.01 * rim, &|x| {
                let p = c + out * x + solidcore::Vec3::new(0.0, 0.0, up);
                p.distance(solidcore::Point3::ZERO) <= BALL
                    || (over_the_foot(foot, p) && nearest_foot_centre(foot, p).distance(p) >= foot)
            });
            area += weight * half * ball * (side - ball);
            moment += weight * half * ball * (side * side - ball * ball) / 2.0;
        }
        (c, det::atan2(out.x, out.y), area, moment)
    };
    // the foot lies within 0.45 of +y; the rest of the turn is about the ball alone
    let (near, steps) = (0.45, 120);
    let path: Vec<_> = (0..=steps)
        .map(|i| section(near * (2.0 * f64::from(i) / f64::from(steps) - 1.0)))
        .collect();
    let past_the_foot: f64 = path
        .windows(2)
        .map(|w| {
            let ((c0, a0, area0, m0), (c1, a1, area1, m1)) = (w[0], w[1]);
            (area0 + area1) / 2.0 * c0.distance(c1) + (m0 + m1) / 2.0 * (a1 - a0)
        })
        .sum();
    let (c, _, area, moment) = path[0];
    let on_the_ball = (c.x * c.x + c.y * c.y).sqrt() * area + moment;
    past_the_foot + 2.0 * (PI - near) * on_the_ball
}

/// The rim's round reaches the leg's rounded foot, and its ball rolls on over it. That was
/// refused as a boss on a curved face in the band.
fn assert_rim_rounds_past_a_leg(turn: f64) {
    fixes();
    let got = rim_past_a_leg(turn, 1.5, 0.3).unwrap();
    let want = taken_past_a_leg(1.5, 0.3);
    assert!((got - want).abs() < 1e-5, "turn {turn}: {got}, want {want}");
}

#[test]
fn a_rim_rounds_past_a_leg_with_a_rounded_foot() {
    assert_rim_rounds_past_a_leg(143.0);
}

/// The rim's edges are an arc of a quarter turn and one of three: here the leg stands near the
/// end of the long one. The piece of the round from the foot to that end lies behind the plane
/// square to the arc's start, and was turned on past its own end as one before that start.
#[test]
fn a_rim_rounds_past_a_leg_near_the_end_of_a_long_arc() {
    assert_rim_rounds_past_a_leg(37.0);
}

/// A leg with a sharp foot is still refused: the rim's round touches the ball down to
/// z = 6 (20 / 18) = 6.67, below the leg's top at z = 7.
#[test]
fn a_rim_is_not_rounded_into_a_leg_with_a_sharp_foot() {
    fixes();
    let sharp = rim_past_a_leg(143.0, 0.0, 2.0);
    assert!(sharp.is_err(), "{sharp:?}");
}

/// SolidCraft #41919: a rib on a block's side, 1 from a slot exactly as high as the rib, the block
/// going on above both. The round at the rib's foot is wider than the strip to the slot, so its
/// ball rests on the slot's rim. Where the rib ends, the contact on the block's side lies on the
/// slot's end edge, which was read as on the face: the round was refused, and in the app rolled on
/// over the rim. Also with both ends of the rib level with the slot's. The added section is the
/// strip's, up to the ball that touches the rib and passes through the rim.
#[test]
fn a_rib_foot_beside_a_slot_as_high_as_the_rib_rests_on_the_slot_s_rim() {
    fixes();
    let top = 10.0;
    for (block_z, slot_z, rib_z) in [(0.0, -1.0, 0.0), (0.0, 3.0, 3.0)] {
        for r in [1.2, 2.0, 2.5] {
            let what = format!("slot and rib from {slot_z} and {rib_z}, r {r}");
            let block = make_box([-20.0, -20.0, block_z], [40.0, 20.0, 20.0]).unwrap();
            let slot = make_box([4.0, -5.0, slot_z], [4.0, 6.0, top - slot_z]).unwrap();
            let side = boolean(block, slot, BooleanOp::Subtract).unwrap().unwrap();
            let rib = make_box([-3.0, -1.0, rib_z], [6.0, 6.0, top - rib_z]).unwrap();
            let b = boolean(side, rib, BooleanOp::Union).unwrap().unwrap();
            let v0 = b.volume(1e-9).unwrap();
            let e = edge_at(&b, [3.0, 0.0, 0.5 * (rib_z + top)]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|err| panic!("{what}: {err:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            // the ball's centre is r from the rib and r from the rim, 1 from the rib: the strip
            // times the centre's height, less the ball's part over the strip
            let u: f64 = r - 1.0;
            let h = (r * r - u * u).sqrt();
            let under = 0.25 * PI * r * r - 0.5 * (u * h + r * r * det::asin(u / r));
            let want = (top - rib_z) * (h - under);
            let added = b.volume(1e-9).unwrap() - v0;
            assert!(
                (added - want).abs() < 1e-6,
                "{what}: adds {added}, not {want}"
            );
        }
    }
}

/// A convex round can consume the small circular face beside its edge altogether. Its
/// support is then the larger cylinder beyond the smooth seam, not the small cylinder's
/// folded offset.
mod round_consumes_small_arc {
    use super::*;
    use solidcore::curve::curve::Curve as KCurve;
    use solidcore::math::Point3;
    use solidcore::primitive::api_curves::{create_arc, create_line_segment};
    use solidcore::sweep::api_brep::create_linear_sweep;

    fn small_height() -> f64 {
        // Internal tangency: the centres are 20 - 3 apart, their x difference 12 - 2.5.
        (17.0_f64.powi(2) - 9.5_f64.powi(2)).sqrt()
    }

    fn wall_end() -> f64 {
        small_height() + (3.0_f64.powi(2) - 2.5_f64.powi(2)).sqrt()
    }

    fn part(scale: f64) -> Body {
        common::built(|k| {
            let h = small_height();
            let join = det::atan2(h, -9.5);
            let end = det::atan2(wall_end() - h, -2.5);
            let p = |x: f64, y: f64| Point3::new(scale * x, scale * y, 0.0);
            let curves = [
                KCurve::from(create_line_segment(p(0.0, 0.0), p(32.0, 0.0))?),
                KCurve::from(create_arc(
                    p(12.0, 0.0),
                    20.0 * scale,
                    0.0,
                    join.to_degrees(),
                )?),
                KCurve::from(create_arc(
                    p(2.5, h),
                    3.0 * scale,
                    join.to_degrees(),
                    end.to_degrees(),
                )?),
                KCurve::from(create_line_segment(p(0.0, wall_end()), p(0.0, 0.0))?),
            ];
            let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
            create_linear_sweep(k, &refs, solidcore::Vec3::Z, 6.0 * scale, true)
        })
    }

    /// Green's theorem: an arc (cx + r cos t, cy + r sin t) contributes
    /// [r² (b-a) + cx r (sin b-sin a) - cy r (cos b-cos a)] / 2 to its area.
    /// All straight edges lie on the coordinate axes and contribute zero.
    fn arc(cx: f64, cy: f64, r: f64, a: f64, b: f64) -> f64 {
        0.5 * (r * r * (b - a) + cx * r * (det::sin(b) - det::sin(a))
            - cy * r * (det::cos(b) - det::cos(a)))
    }

    fn initial_volume() -> f64 {
        let h = small_height();
        let join = det::atan2(h, -9.5);
        let end = det::atan2(wall_end() - h, -2.5);
        6.0 * (arc(12.0, 0.0, 20.0, 0.0, join) + arc(2.5, h, 3.0, join, end))
    }

    fn volume_after(r: f64) -> f64 {
        // After the small arc is consumed, the new centre is (r, y): it is r from
        // x=0 and 20-r from (12,0), hence y²=(20-r)²-(12-r)². The new outline
        // is the R20 arc from 0 to t=atan2(y,r-12), the Rr arc from t to pi,
        // and the two axis segments. Six times its Green integral is, for r=4,
        // 3228.647115435720 mm³ (the input is 3232.798031850659 mm³).
        let y = ((20.0 - r).powi(2) - (12.0 - r).powi(2)).sqrt();
        let t = det::atan2(y, r - 12.0);
        6.0 * (arc(12.0, 0.0, 20.0, 0.0, t) + arc(r, y, r, t, PI))
    }

    fn check(b: &Body, want: f64) {
        let (_, brep) = common::kernel_copy(b);
        assert!(solidcore::topology::brep::p2::is_manifold_solid(&brep).unwrap());
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{report}");
        let got = b.volume(1e-9).unwrap();
        assert!((got - want).abs() < 1e-6, "volume {got}, expected {want}");
    }

    #[test]
    fn larger_round_builds_at_two_sizes_and_turned() {
        fixes();
        for (scale, turned) in [(1.0, false), (2.0, false), (1.0, true)] {
            let b = part(scale);
            let mut pick = [0.0, scale * wall_end(), scale * 3.0];
            if turned {
                // A quarter turn about y, translated: the extrusion no longer follows z.
                b.transform(&[
                    [0.0, 0.0, -1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [40.0, -10.0, 25.0, 1.0],
                ])
                .unwrap();
                pick = [pick[2] + 40.0, pick[1] - 10.0, 25.0 - pick[0]];
            }
            // Rebuild the input through the same record boundary as a saved design.
            let (record, _) = b.to_record().unwrap();
            let (b, _) = Body::from_record(&record, true).unwrap();
            check(&b, initial_volume() * scale.powi(3));
            let e = edge_at(&b, pick);
            blend(&b, Blend::Round, &[e], &[4.0 * scale], &[], Corners::Filled).unwrap();
            check(&b, volume_after(4.0) * scale.powi(3));
            // The consumed face is replaced, not retained as a folded or zero-area sliver.
            let (record, _) = b.to_record().unwrap();
            assert_eq!(record.faces.len(), 6);
            let (rebuilt, _) = Body::from_record(&record, true).unwrap();
            check(&rebuilt, volume_after(4.0) * scale.powi(3));
        }
    }

    #[test]
    fn offset_tangency_and_collapse_do_not_stop_the_roll_onto_the_large_arc() {
        fixes();
        // At 2.75 the old offset circle only touches the wall's offset line; at 3
        // it collapses to its axis. Neither is a singularity of the actual new supports.
        for r in [2.75, 3.0] {
            let b = part(1.0);
            let e = edge_at(&b, [0.0, wall_end(), 3.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
            check(&b, volume_after(r));
        }
    }

    /// What a chamfer leaves that ends `down` along the wall and `along` from the edge, straight, on
    /// the R3 arc carried on past its end, its flat run on to the R20 arc. The outline is that arc
    /// from 0 to where the flat meets it, the flat down to the wall, and the two axis segments.
    fn volume_after_flat(down: f64, along: f64) -> f64 {
        let h = small_height();
        let a = [0.0, wall_end() - down];
        // round from the edge by the chord `along`
        let t = det::atan2(wall_end() - h, -2.5) - 2.0 * (along / 6.0).asin();
        assert!(t < det::atan2(h, -9.5), "{along} ends on the small arc");
        let b = [2.5 + 3.0 * det::cos(t), h + 3.0 * det::sin(t)];
        // |a + s (b - a) - (12, 0)| = 20
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [a[0] - 12.0, a[1]]);
        let (uu, uv) = (u[0] * u[0] + u[1] * u[1], u[0] * v[0] + u[1] * v[1]);
        let s = (-uv + (uv * uv - uu * (v[0] * v[0] + v[1] * v[1] - 400.0)).sqrt()) / uu;
        let q = [a[0] + s * u[0], a[1] + s * u[1]];
        let flat = 0.5 * (q[0] * a[1] - a[0] * q[1]);
        6.0 * (arc(12.0, 0.0, 20.0, 0.0, det::atan2(q[1], q[0] - 12.0)) + flat)
    }

    /// The plate with the edge at the wall's end chamfered, `down` along the wall and `along` on the
    /// small arc, turned out of its plane where `turned`.
    fn chamfered(scale: f64, turned: bool, [down, along]: [f64; 2]) -> solidcore_ops::Result<Body> {
        use solidcore_ops::{chamfer_sides_facing, ChamferSecond};
        let b = part(scale);
        let mut pick = [0.0, scale * wall_end(), scale * 3.0];
        let mut wall = [-1.0, 0.0, 0.0];
        if turned {
            b.transform(&[
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [40.0, -10.0, 25.0, 1.0],
            ])
            .unwrap();
            pick = [pick[2] + 40.0, pick[1] - 10.0, 25.0 - pick[0]];
            wall = [0.0, 0.0, 1.0];
        }
        let e = edge_at(&b, pick);
        if down == along {
            blend(
                &b,
                Blend::Chamfer,
                &[e],
                &[down * scale],
                &[],
                Corners::Filled,
            )?;
        } else {
            let second = ChamferSecond::Distance(along * scale);
            chamfer_sides_facing(&b, &[e], down * scale, second, wall)?;
        }
        Ok(b)
    }

    /// A chamfer longer than the R3 arc beside its edge keeps its flat and runs on to the R20 arc.
    /// From 1.658, where its foot on the wall is level with the small arc's centre, no offsets from
    /// the faces hold it, and it was rolled on by those of a flat section: 4 took 9.143 off
    /// the wall and left 2677.76.
    #[test]
    fn a_chamfer_past_a_short_arc_keeps_its_flat_on_to_the_next_arc() {
        fixes();
        for size in [1.67, 2.0, 2.5, 3.0, 4.0, 4.8] {
            let b = chamfered(1.0, false, [size, size]).unwrap_or_else(|e| panic!("{size}: {e}"));
            check(&b, volume_after_flat(size, size));
        }
        for (scale, turned) in [(2.0, false), (1.0, true), (0.5, true)] {
            for size in [2.0, 4.0] {
                let b = chamfered(scale, turned, [size, size])
                    .unwrap_or_else(|e| panic!("{size} at {scale}: {e}"));
                check(&b, volume_after_flat(size, size) * scale.powi(3));
            }
        }
    }

    /// The same where offsets from the two faces do hold the chamfer, from the small arc's end, a
    /// chord of 1.169 from the edge, up to 1.658: rolled on with those offsets it ended on the wall
    /// where it should and on the R20 arc too near the edge (1.5 left 3228.7187, not 3227.1933).
    #[test]
    fn a_chamfer_just_past_a_short_arc_keeps_its_flat_too() {
        fixes();
        for size in [1.17, 1.18, 1.2, 1.4, 1.5, 1.65, 1.658, 1.659] {
            let b = chamfered(1.0, false, [size, size]).unwrap_or_else(|e| panic!("{size}: {e}"));
            check(&b, volume_after_flat(size, size));
        }
        for (scale, turned) in [(2.0, false), (1.0, true)] {
            let b = chamfered(scale, turned, [1.5, 1.5]).unwrap();
            check(&b, volume_after_flat(1.5, 1.5) * scale.powi(3));
        }
        for sizes in [[1.0, 1.5], [3.0, 1.3]] {
            let b = chamfered(1.0, false, sizes).unwrap_or_else(|e| panic!("{sizes:?}: {e}"));
            check(&b, volume_after_flat(sizes[0], sizes[1]));
        }
    }

    /// The same with two distances, the longer one on either face.
    #[test]
    fn a_two_distance_chamfer_past_a_short_arc_keeps_its_flat() {
        fixes();
        for sizes in [[2.0, 3.0], [3.0, 2.0], [5.0, 1.5], [1.8, 4.0]] {
            for turned in [false, true] {
                let b = chamfered(1.0, turned, sizes).unwrap_or_else(|e| panic!("{sizes:?}: {e}"));
                check(&b, volume_after_flat(sizes[0], sizes[1]));
            }
        }
    }

    /// The inside corner of a pocket of the plate's outline: the chamfer fills what the plate's
    /// takes off, its flat run on to the R20 wall.
    #[test]
    fn a_chamfer_in_a_pocket_s_corner_past_a_short_arc_keeps_its_flat() {
        fixes();
        for size in [1.67, 2.0, 3.0, 4.0] {
            let corners = [[-10.0, -10.0], [42.0, -10.0], [42.0, 30.0], [-10.0, 30.0]];
            let outer = Region2 {
                outer: Loop2::polygon(&corners.map(|[x, y]| Vec2::new(x, y))),
                holes: vec![],
            };
            let plane = Plane {
                origin: Vec3::new(0.0, 0.0, 0.0),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, 1.0, 0.0),
            };
            let block = extrude_planar_regions(&plane, &[outer], 0.0, 6.0).unwrap();
            let b = boolean(block, part(1.0), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let whole = 52.0 * 40.0 * 6.0;
            check(&b, whole - initial_volume());
            let e = edge_at(&b, [0.0, wall_end(), 3.0]);
            blend(&b, Blend::Chamfer, &[e], &[size], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{size}: {e}"));
            check(&b, whole - volume_after_flat(size, size));
        }
    }

    /// The short arc runs into a flat side instead: the wall `x = 0` up to `y = 10`, an arc of radius
    /// 3 about (2.5, 10 - s) with `s = sqrt(3^2 - 2.5^2)`, from the wall round to 125 degrees,
    /// and its tangent there on to `x = 30`. The chamfer's flat is run on to that side, by hand as
    /// two lines that meet.
    #[test]
    fn a_chamfer_past_a_short_arc_keeps_its_flat_on_to_a_flat_side() {
        fixes();
        let c = [2.5, 10.0 - (9.0_f64 - 6.25).sqrt()];
        let start = det::atan2(10.0 - c[1], -2.5);
        let end = 125.0_f64.to_radians();
        let far = [c[0] + 3.0 * det::cos(end), c[1] + 3.0 * det::sin(end)];
        let slope = -det::cos(end) / det::sin(end);
        let last = far[1] + slope * (30.0 - far[0]);
        let b = || {
            common::built(|k| {
                let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
                let curves = [
                    KCurve::from(create_line_segment(p(0.0, 0.0), p(30.0, 0.0))?),
                    KCurve::from(create_line_segment(p(30.0, 0.0), p(30.0, last))?),
                    KCurve::from(create_line_segment(p(30.0, last), p(far[0], far[1]))?),
                    KCurve::from(create_arc(p(c[0], c[1]), 3.0, 125.0, start.to_degrees())?),
                    KCurve::from(create_line_segment(p(0.0, 10.0), p(0.0, 0.0))?),
                ];
                let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
                create_linear_sweep(k, &refs, solidcore::Vec3::Z, 6.0, true)
            })
        };
        // twice a polygon's area over the axes' corner: the sides x = 30 and the slope, then `rest`
        let sides = |from: [f64; 2]| 30.0 * last + (30.0 * from[1] - from[0] * last);
        check(
            &b(),
            3.0 * sides(far) + 6.0 * arc(c[0], c[1], 3.0, end, start),
        );
        let long = 3.0 * (start - end);
        for size in [1.67, 2.0, 3.0, 4.0, 5.0] {
            let t = start - 2.0 * (size / 6.0_f64).asin();
            assert!(3.0 * (start - t) > long, "{size} ends on the arc");
            let a = [0.0, 10.0 - size];
            let u = [c[0] + 3.0 * det::cos(t), c[1] + 3.0 * det::sin(t) - a[1]];
            // a + s u on the side y = far.y + slope (x - far.x)
            let s = (far[1] - slope * far[0] - a[1]) / (u[1] - slope * u[0]);
            let q = [s * u[0], a[1] + s * u[1]];
            let b = b();
            let e = edge_at(&b, [0.0, 10.0, 3.0]);
            blend(&b, Blend::Chamfer, &[e], &[size], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{size}: {e}"));
            check(&b, 3.0 * (sides(q) + q[0] * a[1]));
        }
    }

    /// A chamfer that ends on the small arc itself, past where that arc's centre is level with its
    /// foot on the wall: no offsets hold it, and the small arc running into a flat side it was made
    /// with a straight section's rolled onto that side. It is one flat cut. The wall `x = 0` up to `y = h`, an arc of
    /// radius `r` turning away from it by `corner` and round by `round`, and its tangent.
    #[test]
    fn a_chamfer_ending_on_an_arc_that_no_offsets_hold_is_cut_at_its_size() {
        fixes();
        let h = 160.0;
        for (r, corner, round, size) in [
            (40.78, 31.5_f64, 90.0_f64, 32.029),
            (40.78, 31.5, 90.0, 20.0),
            (7.284, 42.3, 46.7, 5.1963),
        ] {
            let out = corner.to_radians();
            // the arc's angle seen from its centre, at the edge and where the flat starts
            let (start, end) = (PI - out, PI - out - round.to_radians());
            let c = [-r * det::cos(start), h - r * det::sin(start)];
            let far = [c[0] + r * det::cos(end), c[1] + r * det::sin(end)];
            let on = [far[0] + 20.0 * det::sin(end), far[1] - 20.0 * det::cos(end)];
            let right = on[0] + 10.0;
            let b = common::built(|k| {
                let p = |q: [f64; 2]| Point3::new(q[0], q[1], 0.0);
                let line = |a, b| create_line_segment(p(a), p(b)).map(KCurve::from);
                let curves = [
                    line([0.0, 0.0], [right, 0.0])?,
                    line([right, 0.0], [right, on[1]])?,
                    line([right, on[1]], on)?,
                    line(on, far)?,
                    KCurve::from(create_arc(p(c), r, end.to_degrees(), start.to_degrees())?),
                    line([0.0, h], [0.0, 0.0])?,
                ];
                let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
                create_linear_sweep(k, &refs, solidcore::Vec3::Z, 6.0, true)
            });
            let whole = b.volume(1e-9).unwrap();
            // off: between the wall's end and the flat, less the arc's own bulge outside the chord
            let t = start - 2.0 * (size / (2.0 * r)).asin();
            assert!(t > end, "{size} ends past the arc");
            let foot = [c[0] + r * det::cos(t), c[1] + r * det::sin(t)];
            let bulge = r * r * (start - t - det::sin(start - t)) / 2.0;
            let taken = 6.0 * (size * foot[0] / 2.0 + bulge);
            let e = edge_at(&b, [0.0, h, 3.0]);
            let made = blend(&b, Blend::Chamfer, &[e], &[size], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{size} beside {r}: {e}"));
            assert_eq!(made.made.len(), 1, "the chamfer's face");
            check(&b, whole - taken);
        }
    }

    /// The pocket's corner with a slight crease in the wall, 2.756 from the corner and so past where
    /// chamfers of 3 and 4 end: the flat runs on to the wall beyond the crease too.
    #[test]
    fn a_chamfer_past_a_short_arc_and_a_slight_crease_keeps_its_flat_on_both_sides() {
        fixes();
        let crease = 13.0;
        for lean in [0.05_f64, -0.05] {
            // the wall below the crease leans by `lean` degrees
            let slope = lean.to_radians().tan();
            let foot = -slope * crease;
            let block = extrude_planar_regions(
                &Plane {
                    origin: Vec3::new(0.0, 0.0, 0.0),
                    x: Vec3::new(1.0, 0.0, 0.0),
                    y: Vec3::new(0.0, 1.0, 0.0),
                },
                &[Region2 {
                    outer: Loop2::polygon(
                        &[[-10.0, -10.0], [42.0, -10.0], [42.0, 30.0], [-10.0, 30.0]]
                            .map(|[x, y]| Vec2::new(x, y)),
                    ),
                    holes: vec![],
                }],
                0.0,
                6.0,
            )
            .unwrap();
            let plate = common::built(|k| {
                let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
                let h = small_height();
                let end = det::atan2(h, -9.5);
                let start = det::atan2(wall_end() - h, -2.5);
                let curves = [
                    KCurve::from(create_line_segment(p(foot, 0.0), p(32.0, 0.0))?),
                    KCurve::from(create_arc(p(12.0, 0.0), 20.0, 0.0, end.to_degrees())?),
                    KCurve::from(create_arc(
                        p(2.5, h),
                        3.0,
                        end.to_degrees(),
                        start.to_degrees(),
                    )?),
                    KCurve::from(create_line_segment(p(0.0, wall_end()), p(0.0, crease))?),
                    KCurve::from(create_line_segment(p(0.0, crease), p(foot, 0.0))?),
                ];
                let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
                create_linear_sweep(k, &refs, solidcore::Vec3::Z, 6.0, true)
            });
            // the sliver between x = 0 and the leaning wall, positive where the plate has it more
            let sliver = 6.0 * slope * crease * crease / 2.0;
            let b = boolean(block, plate, BooleanOp::Subtract).unwrap().unwrap();
            let whole = 52.0 * 40.0 * 6.0;
            check(&b, whole - initial_volume() - sliver);
            for size in [3.0, 4.0] {
                let b = b.copy().unwrap();
                let e = edge_at(&b, [0.0, wall_end(), 3.0]);
                blend(&b, Blend::Chamfer, &[e], &[size], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{size} at {lean}: {e}"));
                // the flat's line, y = low + rise x, meets the leaning wall at x = -slope (crease - y)
                let low = wall_end() - size;
                let t = det::atan2(wall_end() - small_height(), -2.5) - 2.0 * (size / 6.0).asin();
                let rise = (small_height() + 3.0 * det::sin(t) - low) / (2.5 + 3.0 * det::cos(t));
                let x = -slope * (crease - low) / (1.0 - slope * rise);
                // the plate so chamfered has the quadrilateral between x = 0 and the leaning wall too, up
                // to the flat's line: (0, 0), (0, low), (x, low + rise x), (foot, 0), signed
                let beside = -(low * x + foot * (low + rise * x)) / 2.0;
                check(&b, whole - volume_after_flat(size, size) - 6.0 * beside);
            }
        }
    }

    /// The edge together with the wall's top edge, which meets it at a corner: each chamfer is the
    /// size asked, or both are refused. Below the top chamfer the wall ends 4 from the edge.
    #[test]
    fn a_chamfer_past_a_short_arc_picked_with_its_neighbour_is_no_deeper() {
        fixes();
        for size in [1.5, 2.0, 4.0] {
            let b = part(1.0);
            let edges = [
                edge_at(&b, [0.0, wall_end(), 3.0]),
                edge_at(&b, [0.0, wall_end() / 2.0, 6.0]),
            ];
            if blend(&b, Blend::Chamfer, &edges, &[size], &[], Corners::Filled).is_err() {
                continue;
            }
            let on = |y: f64| b.classify_point([0.0, y, 0.5]).unwrap();
            assert_eq!(
                on(wall_end() - size - 0.01),
                solidcore_ops::PointClass::OnBoundary,
                "{size}: too deep"
            );
            assert_eq!(
                on(wall_end() - size + 0.01),
                solidcore_ops::PointClass::Outside,
                "{size}: too shallow"
            );
        }
    }

    #[test]
    fn nearest_existing_round_and_round_on_small_arc_keep_their_volume() {
        fixes();
        // The old offsets stop meeting at r=2.75: |r-2.5|=3-r. Just below
        // that, the existing rollover already builds on the R20 support, unchanged.
        // At r=1 the contact still lies on the small arc, before the smooth seam.
        for r in [2.74, 1.0] {
            let b = part(1.0);
            let e = edge_at(&b, [0.0, wall_end(), 3.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
            let want = if r > 2.0 {
                volume_after(r)
            } else {
                let h = small_height();
                let y = h + ((3.0 - r).powi(2) - (r - 2.5).powi(2)).sqrt();
                let t = det::atan2(y - h, r - 2.5);
                let join = det::atan2(h, -9.5);
                6.0 * (arc(12.0, 0.0, 20.0, 0.0, join)
                    + arc(2.5, h, 3.0, join, t)
                    + arc(r, y, r, t, PI))
            };
            check(&b, want);
        }
    }
}

/// The height of [`drafted_corner`], and the radius of its corner at the foot.
const DRAFTED: (f64, f64) = (30.0, 12.0);

/// A block whose side and corner lean `draft` degrees inward: the side is the plane
/// x = 12 - z tan(draft) over y in -30..0, and the corner a cone about the z axis, 12 wide at the
/// foot, that runs on from the side tangentially along its generator at y = 0. A notch is cut into
/// the side from x = 4 out, over y in -20..-`gap` and z in `z`, so the notch's upright edge
/// x = 12 - z tan(draft), y = -`gap` is `gap` from the cone, all along.
fn drafted_corner(draft: f64, gap: f64, z: [f64; 2]) -> Body {
    let (h, r) = DRAFTED;
    let lean = h * det::tan(draft.to_radians());
    let corner = make_cone([0.0; 3], r, r - lean, h).unwrap();
    let side = make_wedge(
        [-20.0, 0.0, 0.0],
        [20.0 + r, h, 30.0],
        [0.0, 20.0 + r - lean],
        [0.0, 30.0],
    )
    .unwrap();
    // the wedge narrows along its y: stand it up, (x, y, z) to (x, -z, y)
    side.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let body = boolean(side, corner, BooleanOp::Union).unwrap().unwrap();
    let notch = make_box([4.0, -20.0, z[0]], [16.0, 20.0 - gap, z[1] - z[0]]).unwrap();
    boolean(body, notch, BooleanOp::Subtract).unwrap().unwrap()
}

/// `body` with its notch's upright edge by the corner rounded `r`, checked.
fn drafted_edge_rounded(body: Body, draft: f64, gap: f64, z: f64, r: f64) -> Result<Body, Error> {
    let x = DRAFTED.1 - z * det::tan(draft.to_radians());
    let e = edge_at(&body, [x, -gap, z]);
    blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled)?;
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "draft {draft} gap {gap} r {r}: {report}");
    Ok(body)
}

/// The volume of `body` between the heights `z`.
fn volume_between(body: Body, z: [f64; 2]) -> f64 {
    let slab = make_box([-100.0, -100.0, z[0]], [200.0, 200.0, z[1] - z[0]]).unwrap();
    let part = boolean(body, slab, BooleanOp::Intersect).unwrap().unwrap();
    part.volume(1e-9).unwrap()
}

/// A round on the edge of a notch in a drafted side, close enough to the drafted corner that its
/// ball rolls off the side onto the corner's cone, where the edge ends inside the side (the
/// notch's floor or roof). The cap that closes the round there lies on the floor's plane and
/// crosses from the cone to the side at their common generator, where it is split. The split
/// asked whether the cone holds the edge's end and got no answer for a cone, only for a plane or
/// a cylinder, so the cap was not split and the round was refused (status 1001, the corner's
/// edges). With upright walls the corner is a cylinder and the same round was built.
///
/// The expected volume is that of the same edge rounded where the notch runs the whole height,
/// which has no such end, cut to the notch's heights: at each height the two rounds have the same
/// section.
#[test]
fn a_round_rolled_onto_a_drafted_corner_ends_inside_the_side() {
    fixes();
    let full = [0.0, DRAFTED.0];
    for &(draft, gap, r) in &[
        (1.0, 0.5, 0.51),
        (1.0, 0.2, 1.0),
        (0.1, 0.5, 1.0),
        (5.0, 0.5, 2.0),
    ] {
        for z in [[10.0, 20.0], [0.0, 20.0], [10.0, DRAFTED.0]] {
            let mid = (z[0] + z[1]) / 2.0;
            // the notch reaches past an open end
            let cut = |z: [f64; 2]| {
                [
                    if z[0] > 0.0 { z[0] } else { -1.0 },
                    if z[1] < DRAFTED.0 {
                        z[1]
                    } else {
                        DRAFTED.0 + 1.0
                    },
                ]
            };
            let through = drafted_corner(draft, gap, cut(full));
            let through = drafted_edge_rounded(through, draft, gap, mid, r).unwrap();
            let expected = volume_between(through, z);
            let body = drafted_corner(draft, gap, cut(z));
            let body = drafted_edge_rounded(body, draft, gap, mid, r)
                .unwrap_or_else(|err| panic!("draft {draft} gap {gap} r {r} z {z:?}: {err:?}"));
            let v = volume_between(body, z);
            // each body is within its tolerance of the exact one: 1e-5 over a surface under 7000
            assert!(
                (v - expected).abs() < 1e-5 * 7000.0,
                "draft {draft} gap {gap} r {r} z {z:?}: {v}, expected {expected}"
            );
        }
    }
}
