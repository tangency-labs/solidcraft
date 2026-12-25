//! A round whose rail ends past its end face's side edge, on the edge beyond, below the
//! picked edge's own end.
//!
//! The part is a 50 x 50 x 30 box, its upright corner (25, -25) rounded 15, two leaning planes
//! cut off that corner's top and their edge rounded 15, and a vertical bore of radius 9 about
//! (25, -25). The picked edge is where the bore meets the corner's round, from z = 0 up to the
//! leaning round G, at z = 13.963. Beside it the corner's round F ends in two edges: the short
//! one with G, 0.8 long, and then the one with the plane H that G runs on into smoothly. That
//! second edge dips to z = 13.863 before it climbs.
//!
//! Between r = 1.408, where the rail on F passes the short edge's far end, and r = 4.2, where it
//! comes back above z = 13.963, the rail leaves F across F's edge with H, below the picked
//! edge's end. The End had found the rail's end there, but the judge of the rails knew only the
//! short edge as the end's: it took the rail to leave F over a cliff beside the edge, and the
//! round was refused as larger than its faces, while 1 and 5 built.
//!
//! F and the bore are vertical cylinders, so the ball's centre stands on one vertical line and
//! the round is the cylinder of radius r about it. What it takes is the column over the plan
//! region between the sharp corner and that circle, up to G and H: integrated here.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test: the oracle uses roots
use solidcore::math::det;
use solidcore::Vec3;

mod common;

use common::{edge_at, kernel_copy, volume};
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_box, make_cylinder, offset_faces, Body, BooleanOp, CheckLevel};

/// The radius of the upright corner's round and of the leaning planes' edge, and the bore's.
const CORNER: f64 = 15.0;
const BORE: f64 = 9.0;

/// The leaning planes: unit normals out of the part, and a point of each on the top face.
fn planes() -> [(Vec3, Vec3); 2] {
    let (a, b, c) = (3f64.sqrt() / 2.0, 0.5 / 3f64.sqrt(), 1.0 / 6f64.sqrt());
    let s = 6.0 * 3f64.sqrt();
    [
        (Vec3::new(a, -b, c), Vec3::new(25.0, s, 30.0)),
        (Vec3::new(b, -a, c), Vec3::new(-s, -25.0, 30.0)),
    ]
}

/// A block standing on the plane through `p` square to `n`, on the side `n` points to.
fn block_past(n: Vec3, p: Vec3) -> Body {
    let x = Vec3::new(0.0, 0.0, 1.0).cross(n).unitize().unwrap();
    let y = n.cross(x);
    let b = make_box([-200.0, -200.0, 0.0], [400.0, 400.0, 200.0]).unwrap();
    b.transform(&[
        [x.x, x.y, x.z, 0.0],
        [y.x, y.y, y.z, 0.0],
        [n.x, n.y, n.z, 0.0],
        [p.x, p.y, p.z, 1.0],
    ])
    .unwrap();
    b
}

fn part() -> Body {
    common::all_fixes();
    let b = make_box([-25.0, -25.0, 0.0], [50.0, 50.0, 30.0]).unwrap();
    let e = edge_at(&b, [25.0, -25.0, 15.0]);
    blend(&b, Blend::Round, &[e], &[CORNER], &[], Corners::Filled).unwrap();
    let mut b = b;
    let [first, second] = planes();
    for (n, p) in [first, second] {
        b = boolean(b, block_past(n, p), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    // the planes' edge lies over the line y = -x
    let x = 18.0;
    let z = (first.0.dot(first.1) - (first.0.x - first.0.y) * x) / first.0.z;
    let e = edge_at(&b, [x, -x, z]);
    blend(&b, Blend::Round, &[e], &[CORNER], &[], Corners::Filled).unwrap();
    let bore = make_cylinder([25.0, -25.0, -10.0], BORE, 80.0).unwrap();
    boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap()
}

/// The height of the part's top over (x, y) near the bore: on the leaning round between its
/// contacts with the two planes, else on the plane beside it.
fn top(x: f64, y: f64) -> f64 {
    let [(n1, p1), (n2, p2)] = planes();
    let (d1, d2) = (n1.dot(p1), n2.dot(p2));
    let axis = n1.cross(n2).unitize().unwrap();
    // the point of the round's axis nearest the origin: CORNER inside both planes
    let c = n1.dot(n2);
    let (h1, h2) = (d1 - CORNER, d2 - CORNER);
    let k = 1.0 / (1.0 - c * c);
    let at = n1 * ((h1 - c * h2) * k) + n2 * ((h2 - c * h1) * k);
    let across = |v: Vec3| v - axis * v.dot(axis);
    let o = across(Vec3::new(x, y, 0.0) - at);
    let e = across(Vec3::new(0.0, 0.0, 1.0));
    let (qa, qb, qc) = (e.dot(e), 2.0 * o.dot(e), o.dot(o) - CORNER * CORNER);
    let disc = qb * qb - 4.0 * qa * qc;
    if disc >= 0.0 {
        let z = (disc.sqrt() - qb) / (2.0 * qa);
        let out = (o + e * z) * (1.0 / CORNER);
        let middle = (n1 + n2).unitize().unwrap();
        if out.dot(middle) >= n1.dot(middle) {
            return z;
        }
    }
    let on = |n: Vec3, d: f64| (d - n.x * x - n.y * y) / n.z;
    on(n1, d1).min(on(n2, d2))
}

/// Where circles of radii `r1` about (10, -10) and `r2` about (25, -25) meet on the side of the
/// picked edge.
fn meet(r1: f64, r2: f64) -> [f64; 2] {
    let d = 15.0 * 2f64.sqrt();
    let along = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let aside = (r1 * r1 - along * along).sqrt();
    let s = 0.5f64.sqrt();
    [10.0 + s * (along + aside), -10.0 + s * (aside - along)]
}

/// Gauss's five points and weights on [-1, 1].
const GAUSS: [(f64, f64); 5] = [
    (-0.906_179_845_938_664, 0.236_926_885_056_189_1),
    (-0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (0.0, 0.568_888_888_888_888_9),
    (0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (0.906_179_845_938_664, 0.236_926_885_056_189_1),
];

/// The integral of `f` over [a, b] on `n` equal pieces.
fn integral(a: f64, b: f64, n: u32, f: impl Fn(f64) -> f64) -> f64 {
    let h = (b - a) / f64::from(n);
    (0..n)
        .map(|i| {
            let mid = a + (f64::from(i) + 0.5) * h;
            GAUSS
                .iter()
                .map(|&(x, w)| w * f(mid + 0.5 * h * x))
                .sum::<f64>()
                * 0.5
                * h
        })
        .sum()
}

/// What the round of radius `r` takes: the top's height over the plan region between the round's
/// circle and the sharp corner, in polar coordinates about the circle's centre.
fn taken(r: f64) -> f64 {
    let centre = meet(CORNER - r, BORE + r);
    let sharp = meet(CORNER, BORE);
    // how far from the centre, heading t, the region ends: on F or on the bore
    let (wx, wy) = (centre[0] - 10.0, centre[1] + 10.0);
    let (bx, by) = (centre[0] - 25.0, centre[1] + 25.0);
    let end = |t: f64| {
        let (s, c) = det::sin_cos(t);
        let w = wx * c + wy * s;
        let on_f = (w * w - (wx * wx + wy * wy - CORNER * CORNER)).sqrt() - w;
        let b = bx * c + by * s;
        let disc = b * b - (bx * bx + by * by - BORE * BORE);
        if disc >= 0.0 && -b - disc.sqrt() > 0.0 {
            on_f.min(-b - disc.sqrt())
        } else {
            on_f
        }
    };
    let column = |t: f64| {
        let (s, c) = det::sin_cos(t);
        integral(r, end(t), 12, |q| {
            q * top(centre[0] + q * c, centre[1] + q * s)
        })
    };
    // from the contact with the bore, over the sharp corner, to the contact with F
    let from = det::atan2(-by, -bx);
    let over = det::atan2(sharp[1] - centre[1], sharp[0] - centre[0]);
    let to = det::atan2(wy, wx);
    integral(from, over, 100, column) + integral(over, to, 100, column)
}

/// The part with the picked corner edges (`both`, or the one on F) rounded `r`, checked: what it
/// took, against the integral.
fn assert_round(r: f64, both: bool) {
    let b = part();
    let before = volume(&b);
    let [x, y] = meet(CORNER, BORE);
    let mut edges = vec![edge_at(&b, [x, y, 7.0])];
    if both {
        edges.push(edge_at(&b, [-y, -x, 7.0]));
    }
    let n = edges.len();
    blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("r {r}: {e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r {r}: {}", report.text);
    // the round is one face, and takes none away: G and H both end it
    let (_, brep) = kernel_copy(&b);
    assert_eq!(brep.face_list().len(), 12 + n, "r {r}");
    let (took, want) = (before - volume(&b), taken(r) * if both { 2.0 } else { 1.0 });
    assert!((took - want).abs() < 1e-8, "r {r}: took {took}, not {want}");
}

/// 1.408011173853933 is the radius whose rail passes the short edge's far end.
#[test]
fn a_round_ending_on_the_edge_beyond_its_side_edge_builds_at_every_size() {
    for r in [
        0.5, 1.0, 1.4, 1.407, 1.408, 1.409, 1.41, 1.45, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.15, 4.2,
        4.25, 5.0, 7.0,
    ] {
        assert_round(r, false);
    }
}

#[test]
fn both_corners_round_together() {
    for r in [1.0, 2.0, 3.0, 4.0, 5.0] {
        assert_round(r, true);
    }
}

/// A 60 x 30 x 20 box with its top front edge rounded `r` and a bore of radius 3 through it from
/// front to back, about (22, 9), with its seam `seam` round from +x towards +z.
fn bored(r: f64, seam: f64) -> Body {
    let b = make_box([0.0; 3], [60.0, 30.0, 20.0]).unwrap();
    let e = edge_at(&b, [30.0, 0.0, 20.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let bore = make_cylinder([0.0; 3], 3.0, 50.0).unwrap();
    let (s, c) = det::sin_cos(seam.to_radians());
    bore.transform(&[
        [c, 0.0, s, 0.0],
        [s, 0.0, -c, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [22.0, -10.0, 9.0, 1.0],
    ])
    .unwrap();
    boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap()
}

/// What is left of [`bored`] with its top at `h`, inside the bore's height: the box less the
/// round and the bore, and what the two share, which is the round's depth times the bore's width
/// at each height the round spans.
fn bored_volume(h: f64, r: f64) -> f64 {
    let width = |z: f64| 2.0 * (9.0 - (z - 9.0) * (z - 9.0)).sqrt();
    let up = h - 9.0;
    let half = (9.0 - up * up).sqrt();
    let bore = 4.5 * std::f64::consts::PI + up * half + 9.0 * det::atan2(up, half);
    let shared = integral(h - r, h, 400, |z| {
        let t = z - (h - r);
        (r - (r * r - t * t).sqrt()) * width(z)
    });
    1800.0 * h - 30.0 * bore - 60.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4) + shared
}

/// The rounded top moved down into the bore, which opens it into a groove: the round goes back on
/// either side. With the seam between the groove's lip and the round's rail (30 and 150 degrees
/// here, one at each lip) the rail leaves the front face across the edge beyond its side edge, and
/// comes back onto it over the same edge past the groove (SolidCraft #37597).
#[test]
fn a_rounded_top_moved_down_into_a_bore_keeps_its_round() {
    let mut failed = Vec::new();
    for seam in [0.0, 30.0, 90.0, 150.0, 270.0] {
        for (h, r) in [(11.0, 1.0), (11.0, 1.5), (11.44, 1.0), (11.44, 3.0)] {
            let b = bored(r, seam);
            let order = b.to_record().unwrap().1;
            let top = b
                .face_at(&order, [40.0, 16.0, 20.0], 1e-3)
                .unwrap()
                .unwrap();
            if let Err(e) = offset_faces(&b, &order, &[top], h - 20.0) {
                failed.push(format!("seam {seam}, top {h}, r {r}: {e}"));
                continue;
            }
            let report = b.check(CheckLevel::All).unwrap();
            let (got, want) = (volume(&b), bored_volume(h, r));
            if !report.is_valid() || (got - want).abs() > 1e-4 {
                failed.push(format!(
                    "seam {seam}, top {h}, r {r}: {got}, not {want} {}",
                    report.text
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
