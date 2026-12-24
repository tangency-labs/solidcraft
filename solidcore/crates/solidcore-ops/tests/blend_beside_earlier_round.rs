//! A round on a hump's rim beside an earlier round that ends against the hump.
//!
//! A pad with its top at z = 13 carries a hump, a segment of a cylinder about a line along y,
//! and an oblique plane cuts the fronts of both, so the hump's rim with that wall is an arc of an
//! ellipse. The pad's top edge along the wall, left of the hump, is rounded first. That round's
//! end is closed by the hump's cylinder carried on below z = 13, a cap whose edge with the wall
//! runs on tangentially from the hump's rim. A round of the rim takes the cap's edge into its
//! chain, and its rail on the cap ran off the cap into the earlier round: refused as running into
//! the material, while both edges in one blend built.
//!
//! What the rounds take is integrated here without the kernel. A ball's round of a convex edge
//! leaves the union of the balls that fit: at depth v behind the wall, the plane of the balls'
//! centres' locus (depth r) grown by sqrt(r^2 - (r - v)^2). For the pad the locus is z <= 13 - r,
//! for the hump the ellipse of the cylinder of radius R - r. The rounded body is the union of the
//! rounded pad and the rounded hump.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test: the oracle uses roots

mod common;

use common::{edge_at, kernel_copy, volume, wall_angle};
use solidcore::Vec3;
use solidcore_ops::blend::{blend, Blend, Blended, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::provenance::{Carrier, Provenance, FIRST_ID};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp};

const R: f64 = 7.034;
const TOP: f64 = 13.0;
const HALF: f64 = 5.0;
/// The wall is y = WALL + SLOPE x, the hump's middle x = 0.
const WALL: f64 = 11.3525;
const SLOPE: f64 = 7.152 / 32.0;

fn axis_z() -> f64 {
    TOP - (R * R - HALF * HALF).sqrt()
}

/// (x, z) on the wall, mirrored in x with `side` -1.
fn on_wall(side: f64, x: f64, z: f64) -> [f64; 3] {
    [side * x, WALL + SLOPE * x, z]
}

fn join(a: Body, b: Body, op: BooleanOp) -> Body {
    boolean(a, b, op).unwrap().unwrap()
}

/// How the hump is made: the round's cap is a face of its own, its edge apart from the rim's, or
/// one with the hump's cylinder and its edge one with the rim.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hump {
    Section,
    Cylinder,
}

fn part(hump: Hump, side: f64) -> Body {
    common::all_fixes();
    let pad = make_box([-15.0, 4.0, 6.0], [30.0, 22.0, TOP - 6.0]).unwrap();
    let hump = match hump {
        // the section's arc carried along y
        Hump::Section => {
            let (a, b) = ([-HALF, 4.0, TOP], [HALF, 4.0, TOP]);
            let (c, d) = ([HALF, 4.0, TOP - 1.0], [-HALF, 4.0, TOP - 1.0]);
            let line = |start, end| Curve::Line { start, end };
            let from = (TOP - axis_z()).atan2(HALF);
            let arc = Curve::Arc {
                center: [0.0, 4.0, axis_z()],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: R,
                start: from,
                end: std::f64::consts::PI - from,
            };
            let section = [arc, line(a, d), line(d, c), line(c, b)];
            extrude(
                &section,
                [0.0, 1.0, 0.0],
                18.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        }
        // a whole cylinder cut to the hump
        Hump::Cylinder => {
            let whole = make_cylinder([0.0, 0.0, 0.0], R, 18.0).unwrap();
            whole
                .transform(&[
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 4.0, axis_z(), 1.0],
                ])
                .unwrap();
            let slot = make_box([-HALF, 0.0, 12.0], [2.0 * HALF, 40.0, 10.0]).unwrap();
            join(whole, slot, BooleanOp::Intersect)
        }
    };
    let body = join(pad, hump, BooleanOp::Union);
    let front = make_box([-60.0, -40.0, 0.0], [120.0, 40.0, 30.0]).unwrap();
    let n = (1.0 + SLOPE * SLOPE).sqrt();
    let (c, s) = (1.0 / n, side * SLOPE / n);
    front
        .transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, WALL, 0.0, 1.0],
        ])
        .unwrap();
    join(body, front, BooleanOp::Subtract)
}

/// The volume the pad's round of radius `pad` left of the hump and the rim's of `rim` take.
fn taken(pad: f64, rim: f64) -> f64 {
    let n = (1.0 + SLOPE * SLOPE).sqrt();
    let (cos, sin) = (1.0 / n, SLOPE / n);
    let cylinder = |x: f64| {
        if x.abs() < R {
            axis_z() + (R * R - x * x).sqrt()
        } else {
            0.0
        }
    };
    let depths = [0.0, pad.min(rim), pad.max(rim)];
    let (nv, nx) = (160_u32, 6000_u32);
    let dx = 24.0 / f64::from(nx);
    let mut total = 0.0;
    for w in depths.windows(2) {
        for j in 0..nv {
            // midpoints in q, v = lo + (hi - lo) q^2: the root at v = 0 integrates smoothly
            let q = (f64::from(j) + 0.5) / f64::from(nv);
            let v = w[0] + (w[1] - w[0]) * q * q;
            let dv = (w[1] - w[0]) * 2.0 * q / f64::from(nv);
            let grown = |r: f64| (r * r - (r - v).max(0.0).powi(2)).sqrt();
            // the grown ellipse's top, as points by its parameter, x rising
            let (a, b, g) = ((R - rim) / cos, R - rim, grown(rim));
            let hull: Vec<[f64; 2]> = (0..=4000_u32)
                .map(|i| {
                    let t = std::f64::consts::PI * (1.0 - f64::from(i) / 4000.0);
                    let (ex, ez) = (t.cos(), t.sin());
                    let m = (ex / a).hypot(ez / b);
                    let u = a * ex + g * ex / (a * m);
                    [
                        u * cos + (rim - v) * sin,
                        axis_z() + b * ez + g * ez / (b * m),
                    ]
                })
                .collect();
            let mut at = 0;
            for i in 0..nx {
                let x = -15.0 + (f64::from(i) + 0.5) * dx;
                let sharp = TOP.max(cylinder(x));
                let flat = if x < 0.0 && v < pad {
                    TOP - pad + grown(pad)
                } else {
                    TOP
                };
                let hump = if v < rim {
                    while at + 1 < hull.len() && hull[at + 1][0] < x {
                        at += 1;
                    }
                    match (hull.get(at), hull.get(at + 1)) {
                        (Some(p), Some(q)) if p[0] <= x => {
                            p[1] + (q[1] - p[1]) * (x - p[0]) / (q[0] - p[0])
                        }
                        _ => 0.0,
                    }
                } else {
                    cylinder(x)
                };
                total += (sharp - flat.max(hump)) * dx / cos * dv;
            }
        }
    }
    total
}

fn round(b: &Body, edges: &[usize], sizes: &[f64]) -> solidcore_ops::Result<Blended> {
    blend(b, Blend::Round, edges, sizes, &[], Corners::Filled)
}

/// The part with the pad's edge rounded, then the rim's chain (the rim and the cap's edge).
fn in_turn(hump: Hump, side: f64, pad: f64, rim: f64) -> (Body, solidcore_ops::Result<Blended>) {
    let b = part(hump, side);
    round(&b, &[edge_at(&b, on_wall(side, -10.0, TOP))], &[pad]).unwrap();
    let mut chain = vec![edge_at(&b, on_wall(side, 0.0, axis_z() + R))];
    let cap = cap_edge(&b, side, pad);
    if !chain.contains(&cap) {
        chain.push(cap);
    }
    let made = round(&b, &chain, &[rim]);
    (b, made)
}

/// The cap's edge with the wall: the hump's rim carried on, half way down the pad's round.
fn cap_edge(b: &Body, side: f64, pad: f64) -> usize {
    let z = TOP - 0.5 * pad;
    let x = -(R * R - (z - axis_z()).powi(2)).sqrt();
    edge_at(b, on_wall(side, x, z))
}

/// The rounds' four rails are where the rolling balls touch, over the hump's middle and at
/// x = -10, and the faces are tangent across them.
fn tangent_along_the_rails(b: &Body, side: f64, pad: f64, rim: f64) {
    let n = (1.0 + SLOPE * SLOPE).sqrt();
    let behind = |x: f64, z: f64, r: f64| [side * x, WALL + SLOPE * x + r * n, z];
    let (k, brep) = kernel_copy(b);
    for p in [
        on_wall(side, rim * SLOPE / n, axis_z() + R - rim),
        behind(0.0, axis_z() + R, rim),
        on_wall(side, -10.0, TOP - pad),
        behind(-10.0, TOP, pad),
    ] {
        let e = brep.edge_list()[edge_at(b, p)];
        let angle = wall_angle(&k, &brep, e, Vec3::new(p[0], p[1], p[2]));
        assert!(angle < 1e-4, "{side} {pad} {rim}: {angle} at {p:?}");
    }
}

#[test]
fn rim_round_builds_beside_an_earlier_round_that_ends_on_the_hump() {
    for (hump, side, pad, rim) in [
        (Hump::Section, 1.0, 1.0, 1.0),
        (Hump::Section, -1.0, 1.0, 1.0),
        (Hump::Section, 1.0, 1.0, 0.7),
        (Hump::Section, 1.0, 0.6, 1.0),
        (Hump::Cylinder, 1.0, 1.0, 1.0),
        (Hump::Cylinder, -1.0, 0.6, 1.0),
    ] {
        let sharp = volume(&part(hump, side));
        let (b, made) = in_turn(hump, side, pad, rim);
        let made = made.unwrap_or_else(|e| panic!("{hump:?} {side} {pad} {rim}: {e:?}"));
        let (lost, want) = (sharp - volume(&b), taken(pad, rim));
        assert!(
            (lost - want).abs() < 1e-3,
            "{hump:?} {side} {pad} {rim}: took {lost}, not {want}"
        );
        tangent_along_the_rails(&b, side, pad, rim);
        // the cap's edge went with the cap and its place is under the rounds: nothing the
        // caller asked for is left sharp
        assert!(!made.dropped.contains(&true), "{hump:?} {side} {pad} {rim}");

        // both edges in one blend of the sharp part give the same solid
        let once = part(hump, side);
        let edges = [
            edge_at(&once, on_wall(side, -10.0, TOP)),
            edge_at(&once, on_wall(side, 0.0, axis_z() + R)),
        ];
        let both = round(&once, &edges, &[pad, rim]).unwrap();
        // the pad's round built again is not a face this blend made
        assert_eq!(
            made.made.len() + 1,
            both.made.len(),
            "{hump:?} {side} {pad} {rim}"
        );
        assert!((volume(&once) - volume(&b)).abs() < 1e-6);
    }
}

/// A lip 1/1.05 thick at the pad's right side: R1 on its top edge overflows its face and takes
/// the upright edge at its corner whole. Asked with the rim, that edge is still reported, and the
/// cap's edge is not.
#[test]
fn an_edge_a_round_removes_is_still_reported_beside_the_rebuilt_round() {
    let thick = 1.0 / 1.05;
    let lip = make_box([14.0, 16.0, TOP - thick], [8.0, 8.0, thick]).unwrap();
    let b = join(part(Hump::Section, 1.0), lip, BooleanOp::Union);
    round(&b, &[edge_at(&b, on_wall(1.0, -10.0, TOP))], &[1.0]).unwrap();
    let edges = [
        edge_at(&b, on_wall(1.0, 0.0, axis_z() + R)),
        cap_edge(&b, 1.0, 1.0),
        edge_at(&b, [22.0, 20.0, TOP]),
        edge_at(&b, [22.0, 16.0, TOP - 0.5 * thick]),
    ];
    let made = round(&b, &edges, &[1.0; 4]).unwrap();
    assert_eq!(made.dropped, [false, false, false, true]);
}

/// A hole drilled through the earlier round after it was made: the round cannot be taken off
/// and built again, so the rim's round stays refused and the body is as it was.
#[test]
fn an_earlier_round_with_a_hole_in_it_is_left_alone() {
    let b = part(Hump::Section, 1.0);
    round(&b, &[edge_at(&b, on_wall(1.0, -10.0, TOP))], &[1.0]).unwrap();
    let drill = make_cylinder([-10.0, WALL - 10.0 * SLOPE + 0.4, 0.0], 0.25, 30.0).unwrap();
    let b = join(b, drill, BooleanOp::Subtract);
    let before = volume(&b);
    let edges = [
        edge_at(&b, on_wall(1.0, 0.0, axis_z() + R)),
        cap_edge(&b, 1.0, 1.0),
    ];
    let refused = round(&b, &edges, &[1.0; 2]).unwrap_err();
    assert!(
        matches!(refused, solidcore_ops::Error::TooLarge { .. }),
        "{refused:?}"
    );
    assert!((volume(&b) - before).abs() < 1e-9);
}

/// A number an application gives a face, carried as its history is.
#[derive(Clone, Debug, PartialEq)]
struct Number(usize);

impl Provenance for Number {
    const ID: u64 = FIRST_ID + 3742;
    fn split(&self, _: Option<&Self>) -> Option<Self> {
        Some(self.clone())
    }
    fn merge(&self, result: Option<&Self>) -> Option<Self> {
        Some(result.unwrap_or(self).clone())
    }
    fn coincident(&self, _: Option<&Self>) -> Option<Self> {
        None
    }
}

/// The earlier round taken off and built again is still the earlier round: every face of the
/// body, that round's too, carries on what the application attached to it, and the only face
/// with nothing attached is the rim's round.
#[test]
fn the_rebuilt_earlier_round_keeps_its_history() {
    for hump in [Hump::Section, Hump::Cylinder] {
        let b = part(hump, 1.0);
        round(&b, &[edge_at(&b, on_wall(1.0, -10.0, TOP))], &[1.0]).unwrap();
        let order = b.own_order();
        let count = order.faces.len();
        let numbers = (0..count).map(|i| (Carrier::Face(i), Number(i))).collect();
        b.attach(&order, numbers).unwrap();
        let mut chain = vec![edge_at(&b, on_wall(1.0, 0.0, axis_z() + R))];
        let cap = cap_edge(&b, 1.0, 1.0);
        if !chain.contains(&cap) {
            chain.push(cap);
        }
        round(&b, &chain, &[1.0]).unwrap();
        let mut faces = b.carried::<Number>(&b.own_order()).unwrap().faces;
        faces.sort_by_key(|n| n.as_ref().map(|n| n.0));
        let want: Vec<Option<Number>> = std::iter::once(None)
            .chain((0..count).map(|i| Some(Number(i))))
            .collect();
        assert_eq!(faces, want, "{hump:?}");
    }
}
