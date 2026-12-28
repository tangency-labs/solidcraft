//! Variable rounds built square to their edge ([`RoundSection::SquareToEdge`]) beside the
//! rolling ball ([`RoundSection::RollingBall`], the default), against closed forms.
//!
//! A straight edge between two planes meeting at the angle `a` inside the material, a radius
//! `r(z)` along it. Both rounds put the section's centre in the plane square to the edge at
//! `z`, `r / sin(a / 2)` from it along the bisector, and both touch the faces on the same rails.
//!
//! - Square to the edge, the section in that plane is the circle of radius `r` tangent to
//!   both faces, so the round takes from (or adds to) the corner the area of a constant
//!   round's section at every `z`: `A_S r^2` with `A_S = cot(a / 2) - (pi - a) / 2`, and
//!   the volume is `A_S * integral of r^2 dz`, `A_S (r1^3 - r0^3) / (3 k)` for the linear
//!   law `r = r0 + k z`.
//! - The rolling ball is a right circular cone about the centre line for a linear law; its
//!   section square to the edge is an ellipse (a hyperbola for `|k| > 1`) whose area is
//!   `A_R(k) r^2`, with `s = sin(a / 2)`, `c = cos(a / 2)`, `q = s^2 + c^2 k^2`:
//!   `A_R(k) = c / (s (1 - k^2)) - sqrt(q) acos(sqrt(q)) / (s (1 - k^2)^(3/2))`, which is
//!   `A_S` at `k = 0`. (varrad-measure-b's derivation; it agrees with a slice-by-slice
//!   numeric integration of the union of balls to 1e-10 in volume.)
//!
//! The expected section volumes are brep-bench's (`cases/fillet/variable-radius-*.md`), which
//! are this closed form: the test computes the closed form and holds the bench's ten digits
//! to it as well.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers

mod common;

use common::*;

use std::f64::consts::PI;

use solidcore::kernel::Kernel;
use solidcore::math::det;
use solidcore::surface::surface::SurfaceKind;
use solidcore::Vec3;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{
    blend, fillet_variable_chain_from_section, fillet_variable_from_section, make_box,
    make_cylinder, Blend, Body, CheckLevel, Corners, RoundSection,
};

/// One brep-bench case: the body, the edge (a point on it), the law's start, the radii at
/// its start and end, the edge's length, the angle inside the material, the body's volume,
/// whether the round adds material (a concave edge), and the bench's expected volume.
struct Case {
    name: &'static str,
    body: fn() -> Body,
    at: [f64; 3],
    start: [f64; 3],
    r: [f64; 2],
    length: f64,
    angle: f64,
    base: f64,
    concave: bool,
    bench: f64,
    /// The two faces' outward unit normals at the edge.
    normals: [[f64; 3]; 2],
}

fn cube() -> Body {
    make_box([0.0; 3], [10.0; 3]).unwrap()
}

fn prism(
    points: &[[f64; 2]],
    height: f64,
    direction: [f64; 3],
    plane: fn([f64; 2]) -> [f64; 3],
) -> Body {
    let n = points.len();
    let profile: Vec<Curve> = (0..n)
        .map(|i| Curve::Line {
            start: plane(points[i]),
            end: plane(points[(i + 1) % n]),
        })
        .collect();
    extrude(
        &profile,
        direction,
        height,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// The bench's L block: a 20 x 10 x 4 slab and a 6 x 10 x 12 wall on it (x and z the
/// L's plane, y from 0 to 10).
fn l_block() -> Body {
    let l = [
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 4.0],
        [6.0, 4.0],
        [6.0, 12.0],
        [0.0, 12.0],
    ];
    prism(&l, 10.0, [0.0, 1.0, 0.0], |[x, z]| [x, 0.0, z])
}

/// The bench's hexagonal prism: circumradius 6 about the z axis, 10 high.
fn hex_prism() -> Body {
    let hex: Vec<[f64; 2]> = (0..6)
        .map(|i| {
            let a = f64::from(i) * PI / 3.0;
            [6.0 * det::cos(a), 6.0 * det::sin(a)]
        })
        .collect();
    prism(&hex, 10.0, [0.0, 0.0, 1.0], |[x, y]| [x, y, 0.0])
}

fn cases() -> [Case; 4] {
    [
        Case {
            name: "variable-radius-edge",
            body: cube,
            at: [10.0, 10.0, 5.0],
            start: [10.0, 10.0, 0.0],
            r: [1.0, 2.0],
            length: 10.0,
            angle: PI / 2.0,
            base: 1000.0,
            concave: false,
            bench: 994.992_623_812_6,
            normals: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        },
        Case {
            name: "variable-radius-to-a-point",
            body: cube,
            at: [10.0, 10.0, 5.0],
            start: [10.0, 10.0, 0.0],
            r: [2.0, 0.0],
            length: 10.0,
            angle: PI / 2.0,
            base: 1000.0,
            concave: false,
            bench: 997.138_642_178_6,
            normals: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        },
        Case {
            name: "variable-radius-concave-edge",
            body: l_block,
            at: [6.0, 5.0, 4.0],
            start: [6.0, 0.0, 4.0],
            r: [1.0, 3.0],
            length: 10.0,
            angle: PI / 2.0,
            base: 1280.0,
            concave: true,
            bench: 1_289.299_412_919_4,
            normals: [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        },
        Case {
            name: "variable-radius-obtuse-edge",
            body: hex_prism,
            at: [6.0, 0.0, 5.0],
            start: [6.0, 0.0, 0.0],
            r: [1.0, 4.0],
            length: 10.0,
            angle: 2.0 * PI / 3.0,
            base: 540.0 * 1.732_050_807_568_877_2,
            concave: false,
            bench: 931.544_831_535_8,
            normals: [
                [0.866_025_403_784_438_6, 0.5, 0.0],
                [0.866_025_403_784_438_6, -0.5, 0.0],
            ],
        },
    ]
}

/// The area a round of radius 1 takes from (or adds to) the corner of angle `a`, in the
/// plane square to the edge: the square-to-edge circle's (`k` unused) or the rolling ball's
/// ellipse for the slope `k`.
fn section_area(section: RoundSection, a: f64, k: f64) -> f64 {
    let (s, c) = (det::sin(a / 2.0), det::cos(a / 2.0));
    match section {
        RoundSection::SquareToEdge => c / s - (PI - a) / 2.0,
        RoundSection::RollingBall => {
            let q = s * s + c * c * k * k;
            let m = 1.0 - k * k;
            c / (s * m) - q.sqrt() * det::acos(q.sqrt()) / (s * m * m.sqrt())
        }
    }
}

/// The closed-form volume of the case's body after the round `section`.
fn expected(c: &Case, section: RoundSection) -> f64 {
    let [r0, r1] = c.r;
    let k = (r1 - r0) / c.length;
    let integral = (det::powi(r1, 3) - det::powi(r0, 3)) / (3.0 * k);
    let change = section_area(section, c.angle, k) * integral;
    if c.concave {
        c.base + change
    } else {
        c.base - change
    }
}

fn rounded(c: &Case, section: RoundSection) -> (Body, f64) {
    let b = (c.body)();
    let e = edge_at(&b, c.at);
    let t = std::time::Instant::now();
    fillet_variable_from_section(&b, e, c.start, 1, &[0.0, 0.0, 1.0, 1.0], &c.r, section)
        .unwrap_or_else(|e| panic!("{} {section:?}: {e:?}", c.name));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    (b, ms)
}

/// The bench's expected volumes are the square-to-edge closed form, to their ten digits.
#[test]
fn the_bench_volumes_are_the_square_to_edge_closed_form() {
    for c in cases() {
        let v = expected(&c, RoundSection::SquareToEdge);
        assert!(
            (v - c.bench).abs() < 1e-9,
            "{}: {v} against {}",
            c.name,
            c.bench
        );
    }
}

/// Each case built both ways is one valid solid whose volume is its own closed form, within
/// the volume's integration accuracy (1e-8 relative, asked of [`Body::volume`]) and the
/// skin's tolerance: within 1e-7 relative. The two closed forms differ by 1.3 % to 3.2 % of
/// the round's own volume (0.016 to 0.12 here), so each build is told from the other.
#[test]
fn a_variable_round_is_its_closed_form_either_way() {
    all_fixes();
    for c in cases() {
        let mut got = Vec::new();
        for section in [RoundSection::RollingBall, RoundSection::SquareToEdge] {
            let (b, ms) = rounded(&c, section);
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{} {section:?}",
                c.name
            );
            let v = volume(&b);
            let want = expected(&c, section);
            eprintln!(
                "{} {section:?}: {v:.10} (closed form {want:.10}, {:.1e}) in {ms:.1} ms",
                c.name,
                v - want
            );
            assert!(
                rel(v, want) < 1e-7,
                "{} {section:?}: {v} against {want}",
                c.name
            );
            got.push(v);
        }
        assert!((got[0] - got[1]).abs() > 1e-3, "{}: {got:?}", c.name);
    }
}

/// Square to the edge, the round meets an end face square to the edge in a circle of the
/// law's radius there: on the cube's bottom face (z = 0), radius 1 about (9, 9, 0); and the
/// to-a-point round's, radius 2 about (8, 8, 0). The edge's curve is that cut within the
/// edge's own tolerance. The rolling ball's meets it in an ellipse through the same rails,
/// whose middle lies off the circle by 8.5e-4 and 6.7e-3 here.
#[test]
fn a_round_square_to_its_edge_meets_its_end_face_in_its_radius() {
    all_fixes();
    for (r, which) in [(1.0, 0), (2.0, 1)] {
        let c = &cases()[which];
        for section in [RoundSection::SquareToEdge, RoundSection::RollingBall] {
            let (b, _) = rounded(c, section);
            let (k, brep) = kernel_copy(&b);
            let centre = Vec3::new(10.0 - r, 10.0 - r, 0.0);
            let mut worst: Option<(f64, f64)> = None;
            for &e in brep.edge_list() {
                let edge = brep.edge(e).unwrap();
                let Some(curve) = edge.curve.as_ref() else {
                    continue;
                };
                let (lo, hi) = (edge.interval.min(), edge.interval.max());
                let points: Vec<Vec3> = (0..=16)
                    .map(|i| {
                        curve
                            .evaluate_point(&k, lo + (hi - lo) * f64::from(i) / 16.0)
                            .unwrap()
                    })
                    .collect();
                // the arc on the bottom face inside the corner's square
                let on_arc = points
                    .iter()
                    .all(|p| p.z.abs() < 1e-9 && p.x > 10.0 - r - 1e-6 && p.y > 10.0 - r - 1e-6)
                    && points
                        .iter()
                        .any(|p| p.x < 10.0 - 1e-3 && p.y < 10.0 - 1e-3);
                if !on_arc {
                    continue;
                }
                let off = points
                    .iter()
                    .map(|p| ((*p - centre).length() - r).abs())
                    .fold(0.0, f64::max);
                let tol = edge.tolerance;
                worst =
                    Some(worst.map_or((off, tol), |(w, t): (f64, f64)| (w.max(off), t.max(tol))));
            }
            let (off, tol) =
                worst.unwrap_or_else(|| panic!("{} {section:?}: no arc at z = 0", c.name));
            eprintln!(
                "{} {section:?}: {off:.1e} off the circle, edge tolerance {tol:.1e}",
                c.name
            );
            assert!(tol < 1e-4, "{} {section:?}: edge tolerance {tol}", c.name);
            match section {
                RoundSection::SquareToEdge => {
                    assert!(
                        off <= tol,
                        "{} {section:?}: {off} off the circle, over {tol}",
                        c.name
                    );
                }
                RoundSection::RollingBall => {
                    // the ellipse's middle, on the bisector, against the circle's: from the
                    // edge `r (1 / s - 1)` for the circle and `r (1 - sqrt(q)) / (s (1 - k^2))`
                    // for the ellipse (`s = sin(a / 2)`, `q = s^2 + c^2 k^2`); both through the
                    // rails, so the gap is largest there
                    let k = (c.r[1] - c.r[0]) / c.length;
                    let (s, co) = (det::sin(c.angle / 2.0), det::cos(c.angle / 2.0));
                    let q = s * s + co * co * k * k;
                    let gap = r * ((1.0 / s - 1.0) - (1.0 - q.sqrt()) / (s * (1.0 - k * k))).abs();
                    assert!(
                        off > gap / 2.0 && off < gap + tol,
                        "{} {section:?}: {off} off the circle, the ellipse's middle {gap}",
                        c.name
                    );
                }
            }
        }
    }
}

/// Square to the edge on a cylinder's top rim (a closed circle between the top plane and the
/// side, whose normals lie in the planes square to the rim), a smooth law from 2 at the seam up
/// to 4 halfway round and back, builds one valid solid both ways, whose volume lies strictly
/// between the constant rounds' of 2 and 4: each section square to the rim is the circle of the
/// law's radius there, which takes more than radius 2's and less than radius 4's (the sections
/// of a convex corner nest by radius). The same law as the rolling ball's closed-rim test in
/// `blend.rs`.
#[test]
fn a_variable_round_of_a_cylinder_rim_builds_either_way() {
    all_fixes();
    let cylinder = || make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let (at, start) = ([0.0, 20.0, 60.0], [20.0, 0.0, 60.0]);
    let constant = |r: f64| {
        let b = cylinder();
        let e = edge_at(&b, at);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        volume(&b)
    };
    let (v2, v4) = (constant(2.0), constant(4.0));
    let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
    let radii = [2.0, 2.0, 4.0, 2.0, 2.0];
    for section in [RoundSection::RollingBall, RoundSection::SquareToEdge] {
        let b = cylinder();
        let e = edge_at(&b, at);
        let t = std::time::Instant::now();
        fillet_variable_from_section(&b, e, start, 3, &knots, &radii, section)
            .unwrap_or_else(|e| panic!("{section:?}: {e:?}"));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{section:?}");
        let v = volume(&b);
        eprintln!("rim {section:?}: {v:.10} in {ms:.1} ms (constant 2: {v2:.10}, 4: {v4:.10})");
        assert!(
            v4 < v && v < v2,
            "{section:?}: {v} not between {v4} and {v2}"
        );
    }
}

/// The part of a disc of radius `r` about the z axis from angle 0 to `turn`, `height` high,
/// closed along the two radii at the arc's ends (one line where they are one: a half disc).
fn disc_part(r: f64, turn: f64, height: f64) -> Body {
    let end = [r * det::cos(turn), r * det::sin(turn), 0.0];
    let line = |start, end| Curve::Line { start, end };
    let mut outline = vec![Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: 0.0,
        end: turn,
    }];
    if turn == PI {
        outline.push(line(end, [r, 0.0, 0.0]));
    } else {
        outline.push(line(end, [0.0; 3]));
        outline.push(line([0.0; 3], [r, 0.0, 0.0]));
    }
    extrude(
        &outline,
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// The arc on top of part of a disc, whose ends are the round's ends, takes a round square to
/// it. The radius runs from `r0` to `r1` evenly along the arc of radius `big` turning by `a`.
/// The part ends on planes through the disc's axis, square to the arc, so the round takes the
/// section's area `A r^2`, `A = 1 - pi / 4`, times the way its centroid turns. The centroid is
/// `c r` from the corner, `c = (5 / 6 - pi / 4) / A`, so nearer the axis by that. With the
/// means over the arc `m2` of `r^2` and `m3` of `r^3` the volume is `A a (big m2 - c m3)`.
/// Where `r0 = r1` that is the constant fillet's, whose volume it must be too.
///
/// The solve's first guess for a station lies beside it on the wall, where the wall's normal
/// leaves the station's plane, and the stations run on past the arc's ends round its circle:
/// either once refused every such round.
#[test]
fn a_round_square_to_an_open_arc_is_its_closed_form() {
    all_fixes();
    let (big, height) = (15.0, 20.0);
    let area = 1.0 - PI / 4.0;
    let c = (5.0 / 6.0 - PI / 4.0) / area;
    for (turn, r0, r1) in [
        (PI, 2.0, 2.0),
        (PI, 1.0, 2.0),
        (1.1, 1.0, 2.0),
        (4.2, 2.0, 2.0),
        (4.2, 1.0, 2.0),
    ] {
        let part = disc_part(big, turn, height);
        let before = volume(&part);
        let middle = [
            big * det::cos(turn / 2.0),
            big * det::sin(turn / 2.0),
            height,
        ];
        let arc = edge_at(&part, middle);
        let taken_by = |section| {
            let part = disc_part(big, turn, height);
            let start = [big, 0.0, height];
            let knots = [0.0, 0.0, 1.0, 1.0];
            fillet_variable_from_section(&part, arc, start, 1, &knots, &[r0, r1], section)
                .unwrap_or_else(|e| panic!("turn {turn}, {r0} to {r1}, {section:?}: {e:?}"));
            assert!(part.check(CheckLevel::All).unwrap().is_valid());
            before - volume(&part)
        };
        let taken = taken_by(RoundSection::SquareToEdge);
        let m2 = (r0 * r0 + r0 * r1 + r1 * r1) / 3.0;
        let m3 = (r0 + r1) * (r0 * r0 + r1 * r1) / 4.0;
        let closed = area * turn * (big * m2 - c * m3);
        assert!(
            (taken - closed).abs() < 1e-6,
            "turn {turn}, {r0} to {r1}: took {taken}, not {closed}"
        );
        if r0 == r1 {
            blend(&part, Blend::Round, &[arc], &[r0], &[], Corners::Filled).unwrap();
            let constant = before - volume(&part);
            assert!(
                (taken - constant).abs() < 1e-6,
                "turn {turn}: took {taken}, the constant fillet {constant}"
            );
        }
        // the rolling ball rounds the same arc; its section tilts with the slope `k` of the
        // radius along the arc, which changes its area by less than `k^2` of it (the module's
        // `A_R(k)`); and its net, unlike this one's, is off by up to a thousandth of a mm3
        let k = (r1 - r0) / (big * turn);
        let ball = taken_by(RoundSection::RollingBall);
        assert!(
            (ball - taken).abs() < k * k * taken + 1e-3,
            "turn {turn}, {r0} to {r1}: {ball} by the ball, {taken}"
        );
    }
}

/// A line, a quarter circle and a line rounded in one along a plate's top, with a radius that
/// grows so fast from the start that, carried on past the chain's start, it reaches 0 before
/// the round's stations end out there. None of the round is left there once the plate's side
/// has cut it, so it must not refuse the round.
///
/// The law runs along the joined curve, whose speed goes on through its joints: of a quarter
/// circle of radius `q` that is `2 cos(pi / 4) q` at its ends, so it takes `sqrt(2) q` of the
/// law's length, a line its own. The angle at the part `u` of the quarter is read off its
/// rational quadratic. Along a line the round takes `A r^2` a length, along the arc `A r^2 (q - c r)` an angle, as
/// in the test above, `A` and `c` as there.
#[test]
fn a_round_square_to_a_chain_stops_where_its_radius_does() {
    all_fixes();
    let (l1, q, l2, height) = (35.0, 4.5, 31.0, 10.0);
    let (a, b) = (l2 + q, l1 + q);
    let line = |start, end| Curve::Line { start, end };
    let plate = extrude(
        &[
            line([0.0; 3], [a, 0.0, 0.0]),
            line([a, 0.0, 0.0], [a, l1, 0.0]),
            Curve::Arc {
                center: [l2, l1, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: q,
                start: 0.0,
                end: PI / 2.0,
            },
            line([l2, b, 0.0], [0.0, b, 0.0]),
            line([0.0, b, 0.0], [0.0; 3]),
        ],
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let before = volume(&plate);
    let half = 0.5_f64.sqrt();
    let edges = [
        [a, l1 / 2.0, height],
        [l2 + q * half, l1 + q * half, height],
        [l2 / 2.0, b, height],
    ]
    .map(|p| edge_at(&plate, p));
    let (knots, radii, at) = ([0.0, 0.0, 0.72, 1.0, 1.0], [0.45, 2.0, 1.8], 0.72);
    let start = [a, 0.0, height];
    let square = RoundSection::SquareToEdge;
    fillet_variable_chain_from_section(&plate, &edges, start, 1, &knots, &radii, square).unwrap();
    assert!(plate.check(CheckLevel::All).unwrap().is_valid());

    let radius = |t: f64| {
        if t < at {
            radii[0] + (radii[1] - radii[0]) * t / at
        } else {
            radii[1] + (radii[2] - radii[1]) * (t - at) / (1.0 - at)
        }
    };
    let area = 1.0 - PI / 4.0;
    let c = (5.0 / 6.0 - PI / 4.0) / area;
    let quarter = 2.0_f64.sqrt() * q;
    let whole = l1 + quarter + l2;
    let angle = |u: f64| {
        let (n0, n1, n2) = ((1.0 - u) * (1.0 - u), 2.0 * u * (1.0 - u) * half, u * u);
        det::atan2(n1 + n2, n0 + n1)
    };
    let n = 20_000_u32;
    let step = 1.0 / f64::from(n);
    let closed: f64 = (0..n)
        .map(|i| {
            let (u0, u) = (f64::from(i) * step, (f64::from(i) + 0.5) * step);
            let first = radius(u * l1 / whole);
            let round = radius((l1 + u * quarter) / whole);
            let last = radius((l1 + quarter + u * l2) / whole);
            let turned = angle(u0 + step) - angle(u0);
            area * (first * first * l1 * step
                + round * round * (q - c * round) * turned
                + last * last * l2 * step)
        })
        .sum();
    let taken = before - volume(&plate);
    assert!(
        (taken - closed).abs() < 1e-3 * closed,
        "took {taken}, not {closed}"
    );
}

/// The four bench cases built both ways seven times over, interleaved, each build a body:
/// the median times printed for the pull request (CI does not time pull requests).
#[test]
fn both_rounds_build_every_time_timed() {
    all_fixes();
    for c in cases() {
        let mut times = [Vec::new(), Vec::new()];
        for _ in 0..7 {
            for (i, section) in [RoundSection::RollingBall, RoundSection::SquareToEdge]
                .into_iter()
                .enumerate()
            {
                let (_, ms) = rounded(&c, section);
                times[i].push(ms);
            }
        }
        for t in &mut times {
            t.sort_by(f64::total_cmp);
        }
        eprintln!(
            "TIMING {}: rolling ball {:.1} ms, square to edge {:.1} ms (medians of 7)",
            c.name, times[0][3], times[1][3]
        );
    }
}

/// The blend faces of `b` read back through `read` (its `.smb` bytes, or its record), each
/// as whether its definition is square to its edge and the bound its net is proved within
/// afresh ([`ProceduralBlend::recertify`]).
fn definitions(k: &Kernel, brep: &solidcore::Brep) -> Vec<(bool, f64)> {
    brep.face_list()
        .iter()
        .filter_map(|&f| {
            let surface = brep.face(f).unwrap().surface.as_ref()?;
            let SurfaceKind::ProceduralBlend(pb) = surface.kind() else {
                return None;
            };
            Some((pb.is_square_to_edge(), pb.recertify(k).unwrap()))
        })
        .collect()
}

/// The faces of `brep` that are neither planes nor its blends by their definitions: a round's
/// closed form (or a skin).
fn other_faces(brep: &solidcore::Brep) -> Vec<solidcore::FaceId> {
    brep.face_list()
        .iter()
        .copied()
        .filter(|&f| {
            brep.face(f).unwrap().surface.as_ref().is_some_and(|s| {
                !matches!(
                    s.kind(),
                    SurfaceKind::Plane(_) | SurfaceKind::ProceduralBlend(_)
                )
            })
        })
        .collect()
}

/// A round square to its edge is proved: each of its faces is a blend by its definition (the
/// circle about the ball's centre square to the edge), whose net is proved within its bound
/// afresh after the body is read back from its `.smb` bytes and from its record, both of
/// which keep that it is square to its edge; or, between two planes along a straight edge
/// where no definition is made (the round to a point, whose rails meet at its end), its
/// closed form, which is exact: every point of the face's surface over its whole domain is
/// on the circle of the law's radius `r(s)` about `E(s) + r K` in the plane square to the
/// edge at `s` (`K` the centre's offset at radius 1, as far from both planes; `|r|`, the law
/// continued past the edge's ends), to 1e-8 (a thousandth of the edge's tolerance). The rolling ball's blends keep the touch circle's
/// definition.
#[test]
fn a_round_square_to_its_edge_is_its_definition_or_its_closed_form() {
    all_fixes();
    for c in cases() {
        for section in [RoundSection::SquareToEdge, RoundSection::RollingBall] {
            let (b, _) = rounded(&c, section);
            let square = section == RoundSection::SquareToEdge;
            let (k, brep) = kernel_copy(&b);
            let smb = definitions(&k, &brep);
            for (is_square, bound) in &smb {
                assert_eq!(*is_square, square, "{} {section:?}", c.name);
                assert!(
                    *bound > 0.0 && bound.is_finite(),
                    "{} {section:?}: {bound}",
                    c.name
                );
            }
            let (record, _) = b.to_record().unwrap();
            let mut k2 = Kernel {
                fixes: solidcore::kernel::UpstreamFixes::all(),
                ..Kernel::default()
            };
            let (made, _) = solidcore_convert::brep::to_kernel(&mut k2, &record, true).unwrap();
            let read = definitions(&k2, &made);
            assert_eq!(read.len(), smb.len(), "{} {section:?}", c.name);
            assert!(
                read.iter().all(|(s, _)| *s == square),
                "{} {section:?}",
                c.name
            );
            let others = other_faces(&brep);
            eprintln!(
                "{} {section:?}: {} by definition, {} other",
                c.name,
                smb.len(),
                others.len()
            );
            if !square {
                continue;
            }
            assert!(
                !smb.is_empty() || !others.is_empty(),
                "{}: no round face",
                c.name
            );
            let [r0, r1] = c.r;
            let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
            let along = (v(c.at) - v(c.start)) / (v(c.at) - v(c.start)).length();
            let start = v(c.start);
            let [n0, n1] = c.normals.map(v);
            // the centre at radius 1 from the edge: as far from both planes, inside the
            // material (a concave edge: beyond both faces)
            let k_dir = (n0 + n1) * ((if c.concave { 1.0 } else { -1.0 }) / (1.0 + n0.dot(n1)));
            for f in others {
                let surface = brep.face(f).unwrap().surface.clone().unwrap();
                let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
                let mut worst: f64 = 0.0;
                for i in 0..=10 {
                    for j in 0..=10 {
                        let uv = solidcore::Point2::new(
                            dom.min().x + (dom.max().x - dom.min().x) * f64::from(i) / 10.0,
                            dom.min().y + (dom.max().y - dom.min().y) * f64::from(j) / 10.0,
                        );
                        let p = surface.evaluate_point(&k, uv).unwrap();
                        let s = (p - start).dot(along);
                        let r = r0 + (r1 - r0) * s / c.length;
                        let centre = start + along * s + k_dir * r;
                        let off = ((p - centre).length() - r.abs()).abs();
                        worst = worst.max(off);
                    }
                }
                assert!(
                    worst < 1e-8,
                    "{}: closed form {worst} off its circles",
                    c.name
                );
            }
        }
    }
}

/// The radius at `u` of the clamped B-spline law of degree `p` with `knots` and `radii`
/// (de Boor).
fn law_at(p: usize, knots: &[f64], radii: &[f64], u: f64) -> f64 {
    let n = radii.len();
    let span = (p..n)
        .rev()
        .find(|&i| knots[i] <= u)
        .unwrap_or(p)
        .min(n - 1);
    let mut d: Vec<f64> = (0..=p).map(|j| radii[span - p + j]).collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = span - p + j;
            let a = (u - knots[i]) / (knots[i + p + 1 - r] - knots[i]);
            d[j] = (1.0 - a) * d[j - 1] + a * d[j];
        }
    }
    d[p]
}

/// A law that climbs from 1 to 4 within a millimetre along the 30 mm top front edge of a
/// 30 x 20 x 10 block: its rolling balls fold over one another, so the rolling ball is refused
/// (as `blend_tests.rs`' union-of-balls test has it). Square to the edge the round's sections
/// lie in parallel planes, which never fold whatever the law does: it builds, one valid solid
/// whose removed volume is `(1 - pi / 4) * integral of r^2 dx` (each section the corner's
/// circle of radius r), the integral by 64-point composite Gauss-Legendre over each of the
/// law's spans (exact for the cubic's square to rounding), within 1e-7 relative.
#[test]
fn a_round_square_to_its_edge_takes_a_law_the_balls_fold_on() {
    all_fixes();
    let block = || make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let (at, start) = ([15.0, 0.0, 10.0], [0.0, 0.0, 10.0]);
    let knots = [0.0, 0.0, 0.0, 0.0, 0.02, 0.04, 1.0, 1.0, 1.0, 1.0];
    let radii = [1.0, 1.0, 4.0, 4.0, 4.0, 4.0];
    let b = block();
    let e = edge_at(&b, at);
    let rolling =
        fillet_variable_from_section(&b, e, start, 3, &knots, &radii, RoundSection::RollingBall);
    assert!(
        rolling.is_err(),
        "the rolling ball's balls fold: {rolling:?}"
    );
    let b = block();
    let e = edge_at(&b, at);
    fillet_variable_from_section(&b, e, start, 3, &knots, &radii, RoundSection::SquareToEdge)
        .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // Gauss-Legendre, 8 points on [-1, 1], over 8 pieces of each span
    let gl: [(f64, f64); 8] = [
        (-0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
        (-0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
    ];
    let mut integral = 0.0;
    for span in [(0.0, 0.02), (0.02, 0.04), (0.04, 1.0)] {
        for piece in 0..8 {
            let (a, b) = (
                span.0 + (span.1 - span.0) * f64::from(piece) / 8.0,
                span.0 + (span.1 - span.0) * f64::from(piece + 1) / 8.0,
            );
            for (x, w) in gl {
                let u = 0.5 * (a + b) + 0.5 * (b - a) * x;
                let r = law_at(3, &knots, &radii, u);
                integral += w * 0.5 * (b - a) * 30.0 * r * r;
            }
        }
    }
    let want = 6000.0 - (1.0 - PI / 4.0) * integral;
    let v = volume(&b);
    eprintln!("steep law square to edge: {v:.10} against {want:.10}");
    assert!(rel(v, want) < 1e-7, "{v} against {want}");
}
