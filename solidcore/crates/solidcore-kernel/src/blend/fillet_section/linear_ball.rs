//! The rolling ball between two planes whose radius runs linearly along the line of its
//! centres: its definition in closed form (not the fork's).
//!
//! Where the leader is the line of the ball's centres, `c(s) = c0 + s d`, and the law is linear,
//! `r(s) = r0 + s e`, the ball at s is centred at c(s): that point stands r(s) from both planes
//! wherever it does so at two stations, both sides being linear in s. So everything a section is
//! made of is linear in s: the feet `c(s) - r(s) n_i`, the touch circle's centre
//! `c(s) - r(s) e d / d.d` (the general rule of [`super::definition::evaluate_definition`],
//! `(rho - m) . m' / m' . m' = -r r' / d.d`), and the point where the circle's tangents at the
//! feet meet; the half turn between the feet is one angle, so the middle weight is one number.
//! S is a cone, and `S(s, t) = sum_j B_j(t) w_j P_j(s) / sum_j B_j(t) w_j` with each `P_j` a line.
//!
//! The general system solves the same section by Newton steps on truncated series, and its
//! certificate bounds the solved section span by span; this reads both off the definition. A
//! leader that is not the line of the centres (an edge's own line, as the fillet sessions take)
//! is left to the general system, so their rounds evaluate as they always did.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`LinearBall`]           | none     |
//! | [`linear_ball_distance`] | none     |
//!
//! Deviations: none (no upstream counterpart).

use super::recertify::{net_distance, pieces, Hpt};
use super::wall_plane::PlaneFrame;
use crate::error::Result;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::procedural_blend::{BlendDefinition, ProceduralBlend};

/// How far, relative to the definition's size, its curves may be from lines and its centres from
/// standing r(s) off the planes: the rounding of their stored numbers.
const LINEAR_REL: f64 = 1.0e-13;

/// The section in closed form (module docs): over s, each control point `at + s step`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LinearBall {
    points: [[Vec3; 2]; 3],
    weights: [f64; 3],
    /// The unit direction of the line of centres.
    axis: Vec3,
    /// How far the definition is from this form, at most.
    pub(crate) off: f64,
}

/// Whether `a > b`: false for a NaN.
fn exceeds(a: f64, b: f64) -> bool {
    a > b
}

/// `curve` as a line of its own parameter, `(at 0, per unit)`, and how far its control points are
/// from that line's (each at its Greville abscissa); `None` for a rational curve or a degenerate
/// interval.
fn line_of(curve: &BSplineCurve) -> Option<(Vec3, Vec3, f64)> {
    let c = curve.canonical().ok()?;
    if !c.weights.is_empty() {
        return None;
    }
    let knots: Vec<f64> = c
        .knots
        .iter()
        .zip(&c.knot_multiplicities)
        .flat_map(|(&x, &m)| core::iter::repeat_n(x, m))
        .collect();
    let (first, last) = (*c.control_points.first()?, *c.control_points.last()?);
    let (a, b) = (*c.knots.first()?, *c.knots.last()?);
    if !exceeds(b, a) || c.degree == 0 {
        return None;
    }
    let step = (last - first) * (1.0 / (b - a));
    let start = first - step * a;
    let mut off = 0.0_f64;
    for (i, &p) in c.control_points.iter().enumerate() {
        let own = knots.get(i + 1..=i + c.degree)?;
        let at = own.iter().sum::<f64>() / c.degree as f64;
        off = off.max((start + step * at - p).length());
    }
    off.is_finite().then_some((start, step, off))
}

impl LinearBall {
    /// The closed form of `def`, or `None` where it is not such a ball.
    pub(crate) fn of(def: &BlendDefinition) -> Option<Self> {
        if def.order != 1 || def.chamfer.is_some() || def.shared.is_some() {
            return None;
        }
        let law = def.law.as_ref()?;
        let [s0, s1] = &def.supports;
        let planes = [PlaneFrame::of(s0)?, PlaneFrame::of(s1)?];
        let (c0, d, off_line) = line_of(&def.leader)?;
        let (r0, e, off_law) = line_of(law)?;
        let (r0, e) = (r0.x, e.x);
        let (knots, _) = def.leader.knots(None).ok()?;
        let ends = [*knots.first()?, *knots.last()?];
        let dd = d.dot(d);
        if !(dd > 0.0 && dd.is_finite()) {
            return None;
        }
        let mut size = 1.0_f64;
        for s in ends {
            size = size.max((c0 + d * s).length()).max((r0 + e * s).abs());
        }
        // how far each centre stands from the planes less its radius, at both ends (so between)
        let mut off = off_line.max(off_law);
        let mut toward = [Vec3::ZERO; 2];
        for ((n, plane), side) in toward.iter_mut().zip(&planes).zip(def.sides) {
            *n = plane.n * side;
            size = size.max(plane.o.length());
            for s in ends {
                let radius = r0 + e * s;
                if !exceeds(radius, 0.0) {
                    return None;
                }
                off = off.max(((c0 + d * s - plane.o).dot(*n) - radius).abs());
            }
        }
        if !(off.is_finite() && exceeds(LINEAR_REL * size, off)) {
            return None;
        }
        let [n0, n1] = toward;
        // the feet, and the touch circle's centre
        let foot = |n: Vec3| [c0 - n * r0, d - n * e];
        let back = d * (e / dd);
        let (centre, centre_step) = (c0 - back * r0, d - back * e);
        let [f0, f1] = [foot(n0), foot(n1)];
        // the half turn between the feet about the centre: cos^2 of it from the planes' normals
        let (a, b) = (back - n0, back - n1);
        let half = 0.5 * (1.0 + a.dot(b) / (a.length() * b.length()));
        // (a wedge near flat or folded shut has no section the rounding above says enough about)
        if !(half > 1.0e-6 && half < 1.0 - 1.0e-6) {
            return None;
        }
        let meet = |p: Vec3, q: Vec3, m: Vec3| m + ((p + q) * 0.5 - m) * (1.0 / half);
        let [[p, dp], [q, dq]] = [f0, f1];
        let middle = [meet(p, q, centre), meet(dp, dq, centre_step)];
        // a ball `off` from where it should stand moves its feet and the meet of its tangents by
        // at most this many times that (the planes' wedge, then the meet)
        let grown = 8.0 * (off + f64::EPSILON * size) / (half * (1.0 - half));
        grown.is_finite().then_some(Self {
            points: [f0, middle, f1],
            weights: [1.0, half.sqrt(), 1.0],
            axis: d * (1.0 / dd.sqrt()),
            off: grown,
        })
    }

    /// The section's homogeneous control points at `s` over `[a, b]` of its parameter, inside
    /// `[0, 1]` or past it, where a net run on past its rails continues the same rational curve:
    /// its blossom at `(a, a)`, `(a, b)` and `(b, b)`.
    fn section(&self, s: f64, [a, b]: [f64; 2]) -> [Hpt; 3] {
        [(a, a), (a, b), (b, b)].map(|(x, y)| {
            let basis = [(1.0 - x) * (1.0 - y), x + y - 2.0 * x * y, x * y];
            let mut out = (Vec3::ZERO, 0.0);
            for ((c, [at, step]), w) in basis.iter().zip(&self.points).zip(self.weights) {
                out.0 += (*at + *step * s) * (c * w);
                out.1 += c * w;
            }
            out
        })
    }

    /// How far a net's piece over stations `s` and section `t`, its control points at most `far`
    /// from this form's, may be from the definition: in point, and in unit normal. `least` and
    /// `most` are the piece's least and largest weight.
    ///
    /// The definition is at most [`Self::off`] from the form in its control points, which grows
    /// past `[0, 1]` with the sum of the section's basis there. The difference of net and form is a
    /// rational patch of control points at most `f` long: over the piece's own `[0, 1]` its
    /// derivative along is at most `6 f / g` and across at most `6 f / g^2`, `g = least / most`
    /// (the quotient rule on Bernstein forms). The form's own derivatives are square to each
    /// other, as a cone's lines cross its circles: along, every point of a circle moves up the axis
    /// alike; across, a rational quadratic arc runs at `chord / W(t)`, `W` its weight (1 at its
    /// ends), which past `[0, 1]` grows away from the middle. A unit normal turns by at most twice
    /// the sum of the relative errors of the two.
    fn piece_rounding(
        &self,
        [s0, s1]: [f64; 2],
        [t0, t1]: [f64; 2],
        far: f64,
        [least, most]: [f64; 2],
    ) -> NetRounding {
        let [_, w, _] = self.weights;
        let grown = |t: f64| crate::math::det::powi((1.0 - t).abs() + t.abs(), 2);
        let g = least / most;
        let distance = far + self.off * grown(t0).max(grown(t1)) / least.min(1.0);
        let [[p, dp], _, [q, dq]] = self.points;
        let up = (s1 - s0) * dp.dot(self.axis).min(dq.dot(self.axis));
        let chord = |s: f64| (q + dq * s - p - dp * s).length();
        let weight = |t: f64| 1.0 - 2.0 * (1.0 - w) * t * (1.0 - t);
        let slowest = weight(t0).max(weight(t1)).max(1.0);
        let across = (t1 - t0) * chord(s0).min(chord(s1)) / slowest;
        NetRounding {
            distance,
            normal: 2.0 * distance * (6.0 / (g * up) + 6.0 / (g * g * across)),
        }
    }

    /// The partials of S at `(s, t)`, `[i along s][j along t]` to orders `ls` and `lt`: the
    /// quotient rule on the quadratics across, for the value and for its one derivative along.
    pub(crate) fn partials(&self, s: f64, t: f64, ls: usize, lt: usize) -> Vec<Vec<Vec3>> {
        let basis = [
            [(1.0 - t) * (1.0 - t), -2.0 * (1.0 - t), 2.0],
            [2.0 * t * (1.0 - t), 2.0 - 4.0 * t, -4.0],
            [t * t, 2.0 * t, 2.0],
        ];
        let mut out = vec![vec![Vec3::ZERO; lt + 1]; ls + 1];
        for (i, row) in out.iter_mut().enumerate().take(2) {
            // the numerator's and the denominator's derivatives across
            let mut top = [Vec3::ZERO; 3];
            let mut under = [0.0_f64; 3];
            for ((b, [at, step]), &w) in basis.iter().zip(&self.points).zip(&self.weights) {
                let p = if i == 0 { *at + *step * s } else { *step };
                for ((x, y), &bj) in top.iter_mut().zip(under.iter_mut()).zip(b) {
                    *x += p * (w * bj);
                    *y += w * bj;
                }
            }
            let [w, w1, w2] = under;
            // N^(j) = sum_k C(j, k) D^(k) S^(j - k), D's third derivative none
            let (mut before, mut last) = (Vec3::ZERO, Vec3::ZERO);
            for (j, slot) in row.iter_mut().enumerate() {
                let order = j as f64;
                let n = top.get(j).copied().unwrap_or(Vec3::ZERO);
                let value = (n - last * (order * w1) - before * (0.5 * order * (order - 1.0) * w2))
                    * (1.0 / w);
                *slot = value;
                before = last;
                last = value;
            }
        }
        out
    }
}

/// How far the net of a [`LinearBall`]'s blend is from its definition: rounding, both.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NetRounding {
    /// The largest distance of their points at the same parameters.
    pub(crate) distance: f64,
    /// The largest distance of their unit normals there.
    pub(crate) normal: f64,
}

/// How far the net of `pb` is from its definition where that is a [`LinearBall`]: each Bezier
/// piece's control points against the closed form's own over the same stations and section, a line
/// along s written at the piece's degree. `None` where it is not one.
///
/// # Errors
///
/// Those of the net's pieces, and of two nets that do not compare (a weight not positive).
pub(crate) fn net_rounding(pb: &ProceduralBlend) -> Result<Option<NetRounding>> {
    let def = pb.definition();
    let Some(ball) = def.identity.linear_ball(def) else {
        return Ok(None);
    };
    let mut most = NetRounding {
        distance: 0.0,
        normal: 0.0,
    };
    for piece in pieces(pb, 3, 3)? {
        let [a, b] = piece.s;
        let rows: Vec<Vec<Hpt>> = (0..4)
            .map(|i| {
                ball.section(a + (b - a) * f64::from(i) / 3.0, piece.t)
                    .to_vec()
            })
            .collect();
        let far = net_distance(&piece.net, &rows)?;
        let weights = piece
            .net
            .iter()
            .flatten()
            .fold([f64::INFINITY, 0.0], |[lo, hi], &(_, w)| {
                [lo.min(w), hi.max(w)]
            });
        let here = ball.piece_rounding(piece.s, piece.t, far, weights);
        if !(here.distance.is_finite() && here.normal.is_finite() && here.normal >= 0.0) {
            return Ok(None);
        }
        most.distance = most.distance.max(here.distance);
        most.normal = most.normal.max(here.normal);
    }
    Ok(Some(most))
}

/// [`net_rounding`]'s distance.
///
/// # Errors
///
/// Those of [`net_rounding`].
pub(super) fn linear_ball_distance(pb: &ProceduralBlend) -> Result<Option<f64>> {
    Ok(net_rounding(pb)?.map(|n| n.distance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_section::recertify::rebound;
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::geom::extent2d::Extent2d;
    use crate::kernel::Kernel;
    use crate::math::{Point2, Point3, Vec2};
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
    use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
    use crate::nurbs::b_spline_surface_n_lib::EvaluateFlags;
    use crate::surface::plane::Plane;
    use crate::surface::procedural_blend::BlendDefinitionInput;
    use crate::surface::surface::Surface;

    /// The radius `r0` to `r1` along `[0, 1]`, one radius all along where they are equal.
    fn law_of([r0, r1]: [f64; 2]) -> BSplineCurve {
        let [a, b] = [r0, r1].map(|r| Point3::new(r, 0.0, 0.0));
        if r0 == r1 {
            return BSplineCurve::create_degenerate_curve(3, a).unwrap();
        }
        BSplineCurve::create_line_segment(3, a, b).unwrap()
    }

    /// A ball of radius `r0` to `r1` rolling 20 along the edge of a wedge of `degrees`, on
    /// `bow` off the line of its centres at the leader's middle; its supports as planes, or as
    /// the same planes' B-splines, which the closed form does not read. Its net is S's own.
    fn rolled(
        k: &Kernel,
        degrees: f64,
        [r0, r1]: [f64; 2],
        flat: bool,
        bow: f64,
    ) -> ProceduralBlend {
        let half = 0.5 * degrees.to_radians();
        // the wedge's bisector is x, its edge z; the ball's centre is r / sin(half) along x
        let (sin, cos) = (crate::math::det::sin(half), crate::math::det::cos(half));
        let centre = |r: f64, z: f64| Vec3::new(r / sin, 0.0, z);
        let (c0, c1) = (centre(r0, 0.0), centre(r1, 20.0));
        let mut supports = Vec::new();
        let mut seeds = Vec::new();
        let mut rails = Vec::new();
        for up in [1.0, -1.0] {
            let n = Vec3::new(sin, -up * cos, 0.0);
            let (p0, p1) = (c0 - n * r0, c1 - n * r1);
            let x = p1 - p0;
            let length = x.length();
            let mut plane = Surface::from(Plane::new(
                p0,
                x,
                n.cross(x),
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-40.0, -40.0, 80.0, 40.0),
            ));
            if !flat {
                let net = as_b_spline(k, &plane).unwrap().unwrap().into_owned();
                plane = Surface::from(net);
            }
            supports.push(plane);
            rails.push([p0, p1]);
            seeds.push(
                BSplineCurve::create_line_segment(
                    2,
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(length, 0.0, 0.0),
                )
                .unwrap(),
            );
        }
        let leader = if bow == 0.0 {
            BSplineCurve::create_line_segment(3, c0, c1).unwrap()
        } else {
            BSplineCurve::create_line_segment(3, c0 + Vec3::new(0.0, bow, 0.0), c1).unwrap()
        };
        let law = law_of([r0, r1]);
        let net = cone_net(rails[0], rails[1], [c0, c1]);
        let input = BlendDefinitionInput {
            supports: [&supports[0], &supports[1]],
            sides: [1.0, 1.0],
            offsets: [r0, r0],
            law: Some(&law),
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seeds[0], &seeds[1]],
            bound: 1.0e-6,
            chamfer: None,
        };
        ProceduralBlend::create(k, &net, &input, |order, _| order == 1).unwrap()
    }

    /// The cone's net from its contact lines and the balls' centres: each circle's centre is the
    /// foot of its contact on the line of the centres.
    fn cone_net(near: [Vec3; 2], far: [Vec3; 2], [c0, c1]: [Vec3; 2]) -> BSplineSurface {
        let d = c1 - c0;
        let axis = d * (1.0 / d.length());
        let row = |i: usize| {
            let (p, q) = (near[i], far[i]);
            let m = c0 + axis * (p - c0).dot(axis);
            let (a, b) = (p - m, q - m);
            let half = 0.5 * (1.0 + a.dot(b) / (a.length() * b.length()));
            [
                (p, 1.0),
                (m + ((p + q) * 0.5 - m) * (1.0 / half), half.sqrt()),
                (q, 1.0),
            ]
        };
        let (first, last) = (row(0), row(1));
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..4 {
            let share = f64::from(i) / 3.0;
            for (&(p, w), &(q, _)) in first.iter().zip(&last) {
                points.push(p + (q - p) * share);
                weights.push(w);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 4],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap()
    }

    const CASES: [(f64, [f64; 2]); 8] = [
        (90.0, [4.0, 6.0]),
        (90.0, [4.9, 5.1]),
        (90.0, [6.0, 4.0]),
        (40.0, [2.0, 5.0]),
        (60.0, [1.0, 5.0]),
        (150.0, [1.0, 8.0]),
        (120.0, [3.0, 3.001]),
        // one radius all along: the cone is a cylinder
        (90.0, [3.0, 3.0]),
    ];

    /// The closed form's value and partials are the general system's, solved on the same planes
    /// as B-splines, and its points lie on the ball's envelope.
    #[test]
    fn the_closed_form_is_the_general_systems_section() {
        let k = Kernel::default();
        for (degrees, radii) in CASES {
            let own = rolled(&k, degrees, radii, true, 0.0);
            let general = rolled(&k, degrees, radii, false, 0.0);
            assert!(
                LinearBall::of(own.definition()).is_some(),
                "{degrees} {radii:?}"
            );
            assert!(
                LinearBall::of(general.definition()).is_none(),
                "{degrees} {radii:?}"
            );
            for i in 0..=6 {
                for j in 0..=4 {
                    let (s, t) = (f64::from(i) / 6.0, f64::from(j) / 4.0);
                    let a = own.evaluate_definition(&k, s, t, 2, 2).unwrap();
                    let b = general.evaluate_definition(&k, s, t, 2, 2).unwrap();
                    for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
                        assert!(
                            (*x - *y).length() < 1.0e-8,
                            "{degrees} {radii:?} at {s} {t}: {x:?} vs {y:?}"
                        );
                    }
                }
            }
        }
    }

    /// The net is proved on the closed form to rounding, where the general certificate needs
    /// the tolerance or more; a net moved off it is not.
    #[test]
    fn a_cones_net_is_proved_to_rounding() {
        let k = Kernel::default();
        for (degrees, radii) in CASES {
            let mut own = rolled(&k, degrees, radii, true, 0.0);
            let far = linear_ball_distance(&own).unwrap().unwrap();
            assert!(far < 1.0e-9, "{degrees} {radii:?}: {far:e}");
            assert!(rebound(&k, &own, 1.0e-6).unwrap().is_some());
            let place = crate::geom::axis2_placement::Axis2Placement::from_stored(
                Vec3::new(0.0, 1.0e-3, 0.0),
                Vec3::X,
                Vec3::Y,
            );
            own.net_mut().transform(&place, None).unwrap();
            assert!(linear_ball_distance(&own).unwrap().unwrap() > 0.9e-3);
            assert!(rebound(&k, &own, 1.0e-6).unwrap().is_none());
        }
    }

    /// The net's points and unit normals are within the rounding stated for them
    /// ([`net_rounding`]) of the definition's, and that is small enough to add to a lift; a net off
    /// its definition is none.
    #[test]
    fn a_nets_rounding_bounds_its_points_and_normals() {
        let k = Kernel::default();
        for (degrees, radii) in CASES {
            let mut own = rolled(&k, degrees, radii, true, 0.0);
            let stated = own.exact_net().unwrap();
            assert!(stated.normal < 1.0e-7, "{degrees} {radii:?}: {stated:?}");
            let net = Surface::from(own.net().copy());
            for i in 0..=8 {
                for j in 0..=8 {
                    let (s, t) = (f64::from(i) / 8.0, f64::from(j) / 8.0);
                    let on = net
                        .evaluate(&k, Point2::new(s, t), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let of = own.evaluate_definition(&k, s, t, 1, 1).unwrap();
                    let unit_normal = |d: &[Vec<Vec3>]| {
                        let n = d[1][0].cross(d[0][1]);
                        n * (1.0 / n.length())
                    };
                    // (the evaluations' own rounding beside it)
                    let (apart, turned) = (
                        (on[0][0] - of[0][0]).length(),
                        (unit_normal(&on) - unit_normal(&of)).length(),
                    );
                    assert!(
                        apart <= stated.distance + 1.0e-13,
                        "{degrees} {radii:?}: {apart:e}"
                    );
                    assert!(
                        turned <= stated.normal + 1.0e-13,
                        "{degrees} {radii:?}: {turned:e}"
                    );
                }
            }
            let place = crate::geom::axis2_placement::Axis2Placement::from_stored(
                Vec3::new(0.0, 1.0e-6, 0.0),
                Vec3::X,
                Vec3::Y,
            );
            own.net_mut().transform(&place, None).unwrap();
            assert!(own.exact_net().is_none(), "{degrees} {radii:?}");
        }
    }

    /// A piece of the section past `[0, 1]` is the same curve: the closed form's own points there.
    #[test]
    fn a_section_run_on_past_its_rails_is_the_same_curve() {
        let k = Kernel::default();
        for (degrees, radii) in CASES {
            let own = rolled(&k, degrees, radii, true, 0.0);
            let ball = LinearBall::of(own.definition()).unwrap();
            for range in [[-2.0, 0.0], [0.0, 1.0], [0.25, 0.5], [1.0, 3.0]] {
                let row = ball.section(0.3, range);
                for i in 0..=4 {
                    let x = f64::from(i) / 4.0;
                    let basis = [(1.0 - x) * (1.0 - x), 2.0 * x * (1.0 - x), x * x];
                    let (mut p, mut w) = (Vec3::ZERO, 0.0);
                    for (b, &(q, v)) in basis.iter().zip(&row) {
                        p += q * *b;
                        w += v * b;
                    }
                    let t = range[0] + (range[1] - range[0]) * x;
                    let on = ball.partials(0.3, t, 0, 0)[0][0];
                    let gap = (p * (1.0 / w) - on).length();
                    assert!(gap < 1.0e-12, "{degrees} {radii:?} at {t}: {gap:e}");
                }
            }
        }
    }

    /// A ball whose radius comes to nothing at an end, or that stands on two planes folded shut or
    /// opened flat, has no closed form. Between two radii above 0 a linear law has none that is
    /// not; and a radius cannot change as fast as the centre moves, where the balls have no
    /// envelope: the centre stands the radius off both planes, so it would move square to both,
    /// which only planes that are parallel allow.
    #[test]
    fn a_ball_of_no_size_or_between_parallel_planes_has_no_closed_form() {
        let k = Kernel::default();
        // the definition of a ball of these radii, its centres and planes where they belong
        let ball = |degrees: f64, [r0, r1]: [f64; 2]| {
            let mut def = rolled(&k, 90.0, [4.0, 6.0], true, 0.0).definition().clone();
            let half = 0.5 * degrees.to_radians();
            let (sin, cos) = (crate::math::det::sin(half), crate::math::det::cos(half));
            for (support, up) in def.supports.iter_mut().zip([1.0, -1.0]) {
                **support = Surface::from(Plane::new(
                    Vec3::ZERO,
                    Vec3::new(cos, up * sin, 0.0),
                    Vec3::new(0.0, 0.0, up),
                    Vec2::new(1.0, 1.0),
                    &Extent2d::from_bounds(-40.0, -40.0, 80.0, 40.0),
                ));
            }
            let line = |a: Vec3, b: Vec3| BSplineCurve::create_line_segment(3, a, b).unwrap();
            let centre = |r: f64, z: f64| Vec3::new(r / sin, 0.0, z);
            def.leader = line(centre(r0, 0.0), centre(r1, 20.0));
            def.law = Some(law_of([r0, r1]));
            LinearBall::of(&def)
        };
        for (degrees, radii) in CASES {
            assert!(ball(degrees, radii).is_some(), "{degrees} {radii:?}");
        }
        for (degrees, radii) in [
            (90.0, [4.0, 0.0]),
            (90.0, [0.0, 4.0]),
            (90.0, [4.0, -1.0]),
            (0.05, [1.0, 2.0]),
            (179.95, [1.0, 2.0]),
        ] {
            assert!(ball(degrees, radii).is_none(), "{degrees} {radii:?}");
        }
    }

    /// The bound a lift gives its callers has the net's rounding in it: the lift of the round's
    /// contact line on the blend is the lift on its net and that distance more. A net off its
    /// definition by more than rounding is refused.
    #[test]
    fn a_lift_on_the_blend_is_its_nets_and_the_rounding() {
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::surface::surface::exact_pieces::certified_lift;
        let k = Kernel::default();
        for (degrees, radii) in CASES {
            let mut own = rolled(&k, degrees, radii, true, 0.0);
            let stated = own.exact_net().unwrap().distance;
            assert!(stated > 0.0);
            let net = own.net().copy();
            let at = |s: f64| {
                net.evaluate(Point2::new(s, 0.0), 0, 0, EvaluateFlags::default())
                    .unwrap()[0][0]
            };
            let rail = Curve::from(BSplineCurve::create_line_segment(3, at(0.0), at(1.0)).unwrap());
            let trim = Curve::from(
                BSplineCurve::create_line_segment(2, Vec3::ZERO, Point3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            );
            let along = Extent1d::from_min_max(0.0, 1.0);
            let lift = |on: &Surface| certified_lift(&k, on, &trim, &rail, along, 1.0e-6);
            let plain = lift(&Surface::from(net.copy())).unwrap();
            let whole = lift(&Surface::from(own.clone())).unwrap();
            assert!(
                whole >= plain + stated && whole <= plain + 1.01 * stated + 1.0e-15,
                "{degrees} {radii:?}: {whole:e} of {plain:e} and {stated:e}"
            );
            let place = crate::geom::axis2_placement::Axis2Placement::from_stored(
                Vec3::new(0.0, 1.0e-8, 0.0),
                Vec3::X,
                Vec3::Y,
            );
            own.net_mut().transform(&place, None).unwrap();
            assert!(lift(&Surface::from(own)).is_err(), "{degrees} {radii:?}");
        }
    }

    /// A leader that is not the line of the centres is left to the general system.
    #[test]
    fn another_leader_has_no_closed_form() {
        let k = Kernel::default();
        let off = rolled(&k, 90.0, [4.0, 6.0], true, 1.0e-6);
        assert!(LinearBall::of(off.definition()).is_none());
    }
}
