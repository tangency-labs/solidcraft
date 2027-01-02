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

use solidcore::curve::line::Line;
use solidcore::math::det;
use solidcore::Vec3;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{
    blend, fillet_variable_from_section, make_box, make_cylinder, Blend, Body, CheckLevel, Corners,
    RoundSection,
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

/// What is left of a cube of `size` past the plane `x = length + slant * y`: its edge along x at
/// y = 0 on the top is `length` long, between two faces that keep the cube's planes. The edge's
/// curve is an unbounded line, as it is on a part the app cuts.
fn short_edge_of_a_large_block(size: f64, length: f64, slant: f64) -> Body {
    let whole = make_box([0.0; 3], [size; 3]).unwrap();
    let far = 4.0 * size;
    let rest = [
        [length - 10.0 * slant, -10.0],
        [far, -10.0],
        [far, 2.0 * size],
        [length + 2.0 * size * slant, 2.0 * size],
    ];
    let rest = prism(&rest, 2.0 * size, [0.0, 0.0, 1.0], |[x, y]| [x, y, -10.0]);
    let cut = solidcore_ops::boolean::boolean(whole, rest, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e = edge_at(&cut, [length / 2.0, 0.0, size]);
    {
        let mut b = cut.kernel();
        let id = b.edge_list()[e];
        let edge = b.edge(id).unwrap();
        let (lo, hi) = (edge.interval.min(), edge.interval.max());
        let k = solidcore::kernel::Kernel::default();
        let old = edge.curve.as_ref().unwrap();
        let start = old.evaluate_point(&k, lo).unwrap();
        let along = (old.evaluate_point(&k, hi).unwrap() - start) / (hi - lo);
        let line = Line::create_canonical(start - along * lo, along);
        b.edge_mut(id).unwrap().curve = Some(line.into());
    }
    cut
}

/// The knots and control radii of the straight law through the radii `r` at the shares `at`.
fn straight(at: &[f64], r: &[f64]) -> (usize, Vec<f64>, Vec<f64>) {
    let mut knots = vec![0.0];
    knots.extend(at);
    knots.push(1.0);
    (1, knots, r.to_vec())
}

/// Those of the app's smooth law through three radii: two cubics, with the slope between its
/// neighbours at the middle one and the slope to it at each end.
fn smooth(m: f64, [r0, rm, r1]: [f64; 3]) -> (usize, Vec<f64>, Vec<f64>) {
    let h = 1.0 - m;
    let (s0, s1, s2) = ((rm - r0) / m, r1 - r0, (r1 - rm) / h);
    let radii = vec![
        r0,
        r0 + s0 * m / 3.0,
        rm - s1 * m / 3.0,
        rm,
        rm + s1 * h / 3.0,
        r1 - s2 * h / 3.0,
        r1,
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.0, m, m, m, 1.0, 1.0, 1.0, 1.0];
    (3, knots, radii)
}

/// The radius of the law through [`smooth`]'s radii, or [`straight`]'s, at a share of the edge
/// (de Casteljau on the span the share lies in).
fn radius_at((degree, knots, radii): &(usize, Vec<f64>, Vec<f64>), share: f64) -> f64 {
    let mut ends = knots.clone();
    ends.dedup();
    let span = (1..ends.len() - 1).filter(|&i| share > ends[i]).count();
    let x = (share - ends[span]) / (ends[span + 1] - ends[span]);
    let mut points = radii[degree * span..=degree * (span + 1)].to_vec();
    while points.len() > 1 {
        points = points
            .windows(2)
            .map(|p| p[0] + x * (p[1] - p[0]))
            .collect();
    }
    points[0]
}

/// #43473: a short edge on planes stored far larger than their faces, a 300 or 1000 cube cut down
/// to its corner. The round is traced over the whole of the planes, up to 270 edge lengths past
/// the edge. The law's place there was looked for only two lengths out, and the law continued to
/// its true place is no radius of the round: a line falls far below 0, and the cubics of a smooth
/// law reach thousands of times the round's radii. No surface was made ("Fillet Surface Computation
/// Failure").
///
/// Built square to the edge, each takes `A_S` times the integral of `r^2` along the edge; the
/// rolling ball takes what it takes from a block drawn as small as the part.
#[test]
fn a_variable_round_builds_on_planes_far_larger_than_its_faces() {
    all_fixes();
    let laws = [
        (300.0, 12.0, straight(&[0.0, 1.0], &[1.0, 2.0])),
        (300.0, 12.0, straight(&[0.0, 1.0], &[2.9, 3.0])),
        (300.0, 12.0, straight(&[0.0, 1.0], &[0.0, 3.0])),
        (300.0, 12.0, straight(&[0.0, 1.0], &[3.0, 0.0])),
        (300.0, 19.0, straight(&[0.0, 0.22, 1.0], &[1.2, 1.56, 2.66])),
        (300.0, 7.547, smooth(0.524, [2.108, 2.204, 1.853])),
        (1000.0, 5.5, smooth(0.3, [0.7, 1.2, 1.0])),
    ];
    for (size, length, law) in laws {
        let (degree, knots, radii) = &law;
        let taken = |b: &Body, top: f64, section| {
            let before = volume(b);
            let e = edge_at(b, [length / 2.0, 0.0, top]);
            let start = [0.0, 0.0, top];
            fillet_variable_from_section(b, e, start, *degree, knots, radii, section)
                .unwrap_or_else(|e| panic!("{radii:?} {section:?} at {top}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{radii:?}");
            before - volume(b)
        };
        // (Simpson's rule on each half of 2000 steps: far below the tolerance on these laws)
        let n = 4000;
        let square: f64 = (0..=n)
            .map(|i| {
                let weight = match i {
                    0 | 4000 => 1.0,
                    i if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                let r = radius_at(&law, f64::from(i) / f64::from(n));
                weight * r * r * length / (3.0 * f64::from(n))
            })
            .sum();
        let want = section_area(RoundSection::SquareToEdge, PI / 2.0, 0.0) * square;
        let large = || short_edge_of_a_large_block(size, length, 0.0);
        let got = taken(&large(), size, RoundSection::SquareToEdge);
        // (a round's volume is as little as a billionth of the part's)
        let tol = 1e-3 * want + 1e-14 * size * size * size;
        assert!((got - want).abs() < tol, "{radii:?}: {got} vs {want}");

        let small = make_box([0.0; 3], [length, 20.0, 20.0]).unwrap();
        let want = taken(&small, 20.0, RoundSection::RollingBall);
        let got = taken(&large(), size, RoundSection::RollingBall);
        assert!((got - want).abs() < tol, "{radii:?}: {got} vs {want}");
    }
}

/// #43473: where the end face leans outward, the round runs on past the edge's end, and its radius
/// with it: the law levels off only past the last place the end face cuts the round.
///
/// The end face is `x = L + s y`. In the plane square to the edge at `x` the round takes, `u` off
/// the front face, the height `r - sqrt(r^2 - (r - u)^2)`, for `u` from 0 to `r`; past the end only
/// from `u = (x - L) / s` on. With `w = r - u` that is `r w - (w sqrt(r^2 - w^2) + r^2 asin(w /
/// r)) / 2`, which ends where `x - L = s r(x)`.
#[test]
fn a_variable_round_keeps_its_radius_past_a_slanted_end() {
    all_fixes();
    let (length, slant) = (12.0, 1.0);
    for (r0, r1) in [(1.0, 3.0), (3.0, 1.0)] {
        let slope = (r1 - r0) / length;
        let runs_on = slant * r1 / (1.0 - slant * slope);
        let n = 200_000;
        let step = (length + runs_on) / f64::from(n);
        let want: f64 = (0..n)
            .map(|i| {
                let x = (f64::from(i) + 0.5) * step;
                let r = r0 + slope * x;
                let w = (r - ((x - length) / slant).max(0.0)).max(0.0);
                let root = (r * r - w * w).max(0.0).sqrt();
                step * (r * w - 0.5 * (w * root + r * r * det::asin((w / r).min(1.0))))
            })
            .sum();
        let b = short_edge_of_a_large_block(300.0, length, slant);
        let before = volume(&b);
        let e = edge_at(&b, [length / 2.0, 0.0, 300.0]);
        let (_, knots, radii) = straight(&[0.0, 1.0], &[r0, r1]);
        let section = RoundSection::SquareToEdge;
        fillet_variable_from_section(&b, e, [0.0, 0.0, 300.0], 1, &knots, &radii, section)
            .unwrap_or_else(|e| panic!("{r0} to {r1}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{r0} to {r1}");
        let got = before - volume(&b);
        assert!(
            (got - want).abs() < 2e-3 * want,
            "{r0} to {r1}: {got} vs {want}"
        );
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
