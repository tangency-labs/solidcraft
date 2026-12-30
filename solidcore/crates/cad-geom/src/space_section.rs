//! A closed loft section drawn in space (a loop of 3D sketch curves) as a loft pairs it: in a
//! frame of its own, the mean plane of its control points, where it is matched as a planar
//! section is ([`section_frame`]); its spans in a form whose projection into that frame is a
//! plane segment of the same parameter ([`frame_spans`], [`span_in_frame`]); and the part of a
//! span under a part of its projection the matching cut ([`span_part`]). The pairing is decided
//! on the projection; the loft's geometry is the spans' own, split where the pairing cut them.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Plane, Seg2, Vec2, Vec3};

use crate::bezier::{HPoint, SpaceBezier, split};
use crate::close_points::groups_within_or_stop;
use crate::ellipse_distance::Cancelled;
use crate::path::{PathSpan, rotate_about};
use crate::profile::{Seg2Geom as _, bezier};
use crate::ring::Ring;
use crate::sketch::{plane_new, plane_normal, plane_to_world};
use crate::values::Aabb3;
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// How far from square to the frame's normal an arc's axis may lean, as the sine of the angle,
/// and still be a circle in the frame.
const PARALLEL: f64 = 1e-9;

/// The least share of a span's parameter a part takes, and how near an end a cut counts as it.
const END: f64 = 1e-12;

/// The least length (mm) a span's projection has, and how far off its span a part may lie: the
/// join tolerance of a sketch chain, below which the matcher takes a piece for none.
const JOIN: f64 = 1e-6;

/// The cosine of the angle (60°) from which on an outline leans too far to a ring's plane for the
/// ring to be looked for square to that plane ([`loops_inside`]).
const LEAST_FACING: f64 = 0.5;

/// The largest angle (radians) of one rational quadratic piece of an arc that leans to the frame.
const CONIC_ANGLE: f64 = std::f64::consts::FRAC_PI_2;

/// A closed section in its own frame ([`frame_section`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FramedSection {
    /// The frame ([`section_frame`]).
    pub frame: Plane,
    /// The section's spans as [`frame_spans`] gives them, in order.
    pub spans: Vec<PathSpan>,
    /// For each of `spans`, the given span it is (or is a piece of).
    pub of: Vec<usize>,
    /// Each of `spans` projected into the frame ([`span_in_frame`]): the loop a loft pairs.
    pub segs: Vec<Seg2>,
}

/// Why a closed section has no frame its spans project into on their own parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRefusal {
    /// It encloses no area ([`vector_area`]).
    NoArea,
    /// A span that does not evaluate (a point not finite, a weight not positive).
    NotFinite,
    /// A rational span of degree three or more: no plane segment holds its projection.
    Rational,
    /// The given span (its index) square to the frame: its projection is shorter than a sketch
    /// chain's join tolerance.
    Square(usize),
}

/// The closed section `spans` in its frame: the frame ([`section_frame`]), its spans there
/// ([`frame_spans`], each with the given span it comes from) and their projections
/// ([`span_in_frame`]), each longer than a sketch chain's join tolerance.
///
/// # Errors
/// The [`FrameRefusal`] that says why there is none.
pub fn frame_section(spans: &[PathSpan]) -> Result<FramedSection, FrameRefusal> {
    if !spans.iter().all(evaluates) {
        return Err(FrameRefusal::NotFinite);
    }
    // A rational span of degree three or more: refused as such, before its area (which has no
    // rounding bound) is asked.
    if has_rational(spans) {
        return Err(FrameRefusal::Rational);
    }
    let frame = section_frame(spans).ok_or(FrameRefusal::NoArea)?;
    section_in_frame(spans, &frame)
}

/// Whether any of `spans` is a rational span of degree three or more, which no frame takes
/// ([`FrameRefusal::Rational`]) and whose area [`section_frame`] has no rounding bound for (it
/// says no area): ask this first to refuse such a section by its kind.
#[must_use]
pub fn has_rational(spans: &[PathSpan]) -> bool {
    spans.iter().any(|s| {
        in_space(s).is_some_and(|pieces| {
            pieces
                .iter()
                .any(|p| matches!(p, PathSpan::Bezier(b) if standard(b).is_none()))
        })
    })
}

/// The closed section `spans` in the given `frame` (a flat loop's own plane, say, for a loop
/// inside another): as [`frame_section`] has it in the section's own frame.
///
/// # Errors
/// The [`FrameRefusal`] that says why there is none.
pub fn section_in_frame(spans: &[PathSpan], frame: &Plane) -> Result<FramedSection, FrameRefusal> {
    if !spans.iter().all(evaluates) {
        return Err(FrameRefusal::NotFinite);
    }
    let frame = *frame;
    let mut out = FramedSection {
        frame,
        spans: Vec::new(),
        of: Vec::new(),
        segs: Vec::new(),
    };
    for (k, s) in spans.iter().enumerate() {
        let these = frame_spans(std::slice::from_ref(s), &frame).ok_or(FrameRefusal::Rational)?;
        for span in these {
            let seg = span_in_frame(&span, &frame).ok_or(FrameRefusal::Rational)?;
            if collapses(&seg) {
                return Err(FrameRefusal::Square(k));
            }
            out.spans.push(span);
            out.of.push(k);
            out.segs.push(seg);
        }
    }
    Ok(out)
}

/// Whether the plane segment `seg` is no longer than [`JOIN`] (its span stands square to the
/// frame), decided by bounds where they settle it: a path through points on it (its chord, and
/// the way through each of 15 points between) is no longer than it, and its control polygon no
/// shorter, its weights being positive (an arc's length is exact). Only between them does its
/// measured length decide, so a curve whose parameter crowds into its middle (a conic of weight
/// 1e20, whose quadrature misses the ends) is not refused while its ends lie apart. Not finite
/// collapses.
fn collapses(seg: &Seg2) -> bool {
    let (a, b) = (seg.start(), seg.end());
    let through = (1..16_u32)
        .map(|k| {
            let p = seg.point_at(f64::from(k) / 16.0);
            a.dist(p) + p.dist(b)
        })
        .fold(a.dist(b), f64::max);
    if through > JOIN {
        return false;
    }
    let polygon = |p: &[Vec2]| -> f64 {
        p.windows(2)
            .map(|w| w.first().zip(w.last()).map_or(0.0, |(x, y)| x.dist(*y)))
            .sum()
    };
    let most = match *seg {
        Seg2::Line { a, b } => a.dist(b),
        Seg2::Arc { radius, sweep, .. } => radius.abs() * sweep.abs(),
        Seg2::Cubic { p0, p1, p2, p3 } => polygon(&[p0, p1, p2, p3]),
        Seg2::Conic { a, apex, b, w } if w > 0.0 => polygon(&[a, apex, b]),
        Seg2::Conic { .. } => f64::INFINITY,
        Seg2::Bezier { n, p } => p.get(..=usize::from(n)).map_or(f64::INFINITY, polygon),
    };
    if most <= JOIN {
        return true;
    }
    let length = seg.length();
    !length.is_finite() || length <= JOIN
}

/// The vector area (mm²) below which, relative to the square of a section's size, a closed
/// section encloses none: rounding of its curves' points, not an area.
const AREA: f64 = 1e-12;

/// The unit roundoff of `f64`, u = 2^−53.
const UNIT_ROUNDOFF: f64 = f64::EPSILON / 2.0;

/// How many rounded operations, as Higham's γ(k) = k u / (1 − k u) counts them (Accuracy and
/// Stability of Numerical Algorithms, §3.1), stand between one term of
/// [`vector_area_and_rounding`] and its exact value, each relative to that term's size `M`:
/// - a line, ½ (a − o) × (b − o): two differences and a cross product, γ(4) (a component
///   x₁y₂ − x₂y₁ of v × w is at most |v| |w|, which `M` is);
/// - an arc, ½ (reach × chord + axis r² θ): the chord is the radius turned (one `sin_cos`,
///   three scaled vectors added) less the radius, within γ(9) of 4r; reach = (c − o) + along
///   within γ(7); the cross product and the swept r² θ add γ(6): under γ(24);
/// - a conic in closed form: the share's `sqrt`, `acos` or `acosh` and its cancellation (at
///   most 2.6 times where it is taken) under γ(20), and the products and cross products γ(8);
/// - a Bézier span by Gauss–Legendre, translated to `o` first: de Casteljau of degree d ≤ 9
///   for the point and its hodograph, γ(27) each, the quotient rule γ(5), the cross product and
///   weight γ(4), and 128 samples summed, γ(128): γ(191). Its nodes' own rounding moves each
///   sample by at most 2u in t, worth under 2u · 612 R² over the span (|f′| ≤ |r′|² + |r| |r″|),
///   and its remainder is under 1e−20 R² (degree 9, integrand degree 17, on 16 pieces), both
///   inside the 65 operations' slack of 32 R².
///
/// So 256 bounds every kind.
const TERM_OPS: f64 = 256.0;

/// Higham's γ(k) = k u / (1 − k u), infinite where k u reaches one half.
fn gamma(k: f64) -> f64 {
    let ku = k * UNIT_ROUNDOFF;
    if ku < 0.5 {
        ku / (1.0 - ku)
    } else {
        f64::INFINITY
    }
}

/// The vector area ½∮ (r − `about`) × dr of `spans`, each in turn: a line's and an arc's in closed
/// form, a Bézier span's by Gauss–Legendre ([`SpaceBezier::vector_area`]). Of a closed section,
/// its area along its normal, whatever its control points do: a cubic whose control polygon
/// crosses itself to no area still encloses what its curve does. `None` for a span that is not
/// finite.
#[must_use]
pub fn vector_area(spans: &[PathSpan], about: Vec3) -> Option<Vec3> {
    vector_area_and_rounding(spans, about).map(|(area, _)| area)
}

/// [`vector_area`], and a proved bound on how far its rounding can take it from the exact vector
/// area of `spans` as given (an area within it can't be told from none).
///
/// Each term k is computed within γ(c) M(k) of its exact value, each component, c = [`TERM_OPS`],
/// and is itself at most M(k): ½ |a − o| |b − o| for a line; 3 r (|c − o| + r) + r² |θ| for an
/// arc of radius r through θ about centre c (the radius turned about the origin, so the
/// chord's rounding is r's, not the centre's distance from the origin); ½ |p2 − p0|
/// (|p0 − o| + share |p1 − p0|) for a conic in closed form; 32 R² for a Bézier span by
/// Gauss–Legendre, R its control points' farthest from o (|r′| ≤ 9 Δ ≤ 18 R for a polynomial
/// of degree d ≤ 9, Δ the longest leg of its control polygon, and for a conic in standard form
/// with w in [½, 2], whose D ≥ ¾; the quotient rule's products stay under 36 R; its weights sum
/// to one half). Summing n terms one after another adds γ(n−1) Σ |term| (Higham's (4.4)), so
/// each component is within γ(n−1) (1 + γ(c)) Σ M + γ(c) Σ M ≤ γ(n+c) Σ M of the exact one
/// (his Lemma 3.3), the vector within √3 of that and its length within a few u more: the
/// bound is 2 γ(n+c) Σ M. A rational span of degree three or more, which no section frame
/// takes, has none (infinite).
pub(crate) fn vector_area_and_rounding(spans: &[PathSpan], about: Vec3) -> Option<(Vec3, f64)> {
    let mut sum = Vec3::new(0.0, 0.0, 0.0);
    let mut size = 0.0;
    let mut terms = 0.0;
    let line = |a: Vec3, b: Vec3| {
        let (v, w) = (a - about, b - about);
        (v.cross(w) * 0.5, 0.5 * v.len() * w.len())
    };
    for s in spans {
        if !evaluates(s) {
            return None;
        }
        for piece in in_space(s)? {
            let (term, of) = match piece {
                PathSpan::Line { a, b } => line(a, b),
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle,
                } => {
                    // About the axis the radius sweeps r² per radian; its part along the
                    // axis, and the way from `about` to the centre, sweep the chord. The
                    // radius is turned about the origin, so the chord is as exact as it is.
                    let v = a - center;
                    let along = axis * v.dot(axis);
                    let across = v - along;
                    let chord = rotate_about(v, Vec3::ZERO, axis, angle) - v;
                    let (out, r) = (center - about, v.len());
                    let reach = out + along;
                    (
                        (reach.cross(chord) + axis * (across.dot(across) * angle)) * 0.5,
                        3.0 * r * (out.len() + r) + r * r * angle.abs(),
                    )
                }
                // In the form whose integral is exact to rounding: a span of two points is its
                // line whatever its weights, one of even weights a polynomial (exact for
                // Gauss–Legendre at these degrees), a rational quadratic in standard form
                // ([`conic_vector_area`]). Another rational span, which a section frame
                // refuses anyway, is integrated as it is, with no bound.
                PathSpan::Bezier(b) => match standard(&b) {
                    Some(PathSpan::Line { a, b }) => line(a, b),
                    Some(PathSpan::Bezier(even)) => match conic_vector_area(&even, about) {
                        Some(conic) => conic,
                        None => bezier_area(&even, about)?,
                    },
                    _ => (b.vector_area(about)?, f64::INFINITY),
                },
                PathSpan::Curve { .. } => return None,
            };
            sum += term;
            size += of;
            terms += 1.0;
        }
    }
    Some((sum, 2.0 * gamma(terms + TERM_OPS) * size))
}

/// The vector area of the polynomial span or standard conic `b` about `about` by Gauss–Legendre,
/// its control points moved by −`about` first (so its rounding is its own size's, not its
/// distance from the origin), and its size 32 R² for [`vector_area_and_rounding`], R its control
/// points' farthest from `about`. `None` for a control point that is not finite.
fn bezier_area(b: &SpaceBezier, about: Vec3) -> Option<(Vec3, f64)> {
    let moved: Vec<HPoint> = b
        .ctrl()
        .iter()
        .map(|q| q.project().map(|p| HPoint::weighted(p - about, q.w)))
        .collect::<Option<_>>()?;
    let reach = moved
        .iter()
        .filter_map(|q| q.project())
        .map(crate::vec_geom::Vec3Geom::len)
        .fold(0.0, f64::max);
    let area = SpaceBezier::new(&moved)?.vector_area(Vec3::ZERO)?;
    Some((area, 32.0 * reach * reach))
}

/// The vector area ½∫ (r − `about`) × dr of `b` when it is a rational quadratic in standard form
/// (end weights one) whose middle weight `w` lies outside [½, 2], in closed form: there the
/// parameter crowds towards the middle or the ends and Gauss–Legendre misses the arc (with
/// `w` = 1e20 the arc is its control polygon, and the rule measured almost none of it). In
/// the triangle's own coordinates, r − p0 = α (p1 − p0) + β (p2 − p0) with α = 2w t(1 − t) / D,
/// β = t² / D, D = 1 + 2(w − 1) t(1 − t), so α β′ − α′ β = 2w t² / D² and the arc sweeps
/// ½ (p0 − `about`) × (p2 − p0) plus the share [`conic_share`] of ½ (p1 − p0) × (p2 − p0).
/// With its size for [`vector_area_and_rounding`]. `None` for any other span, or a point that
/// is not finite: Gauss–Legendre is exact to rounding there. (On each of its 16 pieces the
/// rule's error falls as ρ^−16, ρ the sum of the semi-axes of the largest ellipse about the
/// piece, foci its ends, clear of the poles of 1/D². For w in [½, 2] the nearest pole, at
/// w = 2, lies 0.366 off [0, 1]; that is 11.7 half-pieces, so ρ ≈ 23 and the error is below
/// 1e-21 of the share, far under rounding.)
fn conic_vector_area(b: &SpaceBezier, about: Vec3) -> Option<(Vec3, f64)> {
    let [q0, q1, q2] = b.ctrl() else { return None };
    #[allow(
        clippy::float_cmp,
        reason = "standard form sets the end weights to one exactly"
    )]
    let standard = q0.w == 1.0 && q2.w == 1.0;
    if !standard || (0.5..=2.0).contains(&q1.w) {
        return None;
    }
    let (p0, p1, p2) = (q0.project()?, q1.project()?, q2.project()?);
    let share = conic_share(q1.w)?;
    let size = 0.5 * (p2 - p0).len() * ((p0 - about).len() + (p1 - p0).len() * share);
    Some((
        ((p0 - about).cross(p2 - p0) + (p1 - p0).cross(p2 - p0) * share) * 0.5,
        size,
    ))
}

/// The share ∫₀¹ 2w t² / D² dt, D = 1 + 2(w − 1) t(1 − t), of its control triangle's area that a
/// conic arc in standard form with middle weight `w` encloses with its chord. Below one (an
/// ellipse: a circular arc of half angle h has w = cos h) it is w (acos w − w s) / s³ with
/// s = √(1 − w²), the circle's segment over its triangle; above one (a hyperbola) its
/// continuation, r (r − acosh w / s²) with s = √(w² − 1) and r = w / s. Both are free of
/// cancellation where [`conic_vector_area`] takes them (w outside [½, 2]): 0 as w goes to 0,
/// 1 as w grows. `None` for a weight that is not finite and positive.
fn conic_share(w: f64) -> Option<f64> {
    if !(w.is_finite() && w > 0.0) {
        return None;
    }
    let share = if w < 1.0 {
        let s = ((1.0 - w) * (1.0 + w)).sqrt();
        w * (crate::det::acos(w) - w * s) / (s * s * s)
    } else {
        let s = (w - 1.0).sqrt() * (w + 1.0).sqrt();
        let r = w / s;
        r * (r - crate::det::acosh(w) / s / s)
    };
    share.is_finite().then_some(share)
}

/// The frame of a closed section: through the centroid of its spans' control points, square to
/// the section's own vector area ([`vector_area`], so the section winds counter-clockwise about
/// it), its x axis towards where the section starts. A planar section's frame is its own plane:
/// every control point of a planar curve (a rational arc's too) lies in it, and its vector area
/// is square to it. `None` for a section that encloses no area (none past its rounding), or a
/// span that is not finite.
#[must_use]
pub fn section_frame(spans: &[PathSpan]) -> Option<Plane> {
    let ring = control_ring(spans)?;
    if ring.is_empty() {
        return None;
    }
    let n = ring.len() as f64;
    let origin = ring.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, p| a + *p) * (1.0 / n);
    let (area, rounding) = vector_area_and_rounding(spans, origin)?;
    let size = ring.iter().map(|p| (*p - origin).len()).fold(0.0, f64::max);
    let len = area.len();
    // Not over the least area, or not past what rounding can make of none (a NaN is not
    // either).
    if len.is_nan() || len <= AREA * (1.0 + size * size) || len <= rounding {
        return None;
    }
    let normal = area * (1.0 / len);
    let start = spans.first()?.start();
    let toward = start - origin;
    let x = toward - normal * toward.dot(normal);
    let x = if x.len() > 1e-9 * (1.0 + toward.len()) {
        x
    } else {
        normal.any_perp()
    };
    plane_new(origin, x, normal.cross(x))
}

/// Moves the control points `ctrl` of a rational curve (each x, y and z times the weight, and the
/// weight) square onto `plane`. Projecting is affine, so the curve they now make is the given one's
/// own projection, on its own parameter; one that lies in the plane stays as it is.
pub fn onto_plane(ctrl: &mut [[f64; 4]], plane: &Plane) {
    let normal = plane_normal(plane);
    for c in ctrl {
        let [x, y, z, w] = *c;
        let p = Vec3::new(x, y, z);
        let q = p - normal * (p - plane.origin * w).dot(normal);
        *c = [q.x, q.y, q.z, w];
    }
}

/// How far `spans` lie from `plane`, decided against `within`: each span as rational Bézier
/// pieces (an arc's as its conics), each in the hull of its control points. A piece whose hull
/// is within `within` is within it; one whose end lies past it is not; one between (its hull
/// past `within`, its ends not) is halved until it is one or the other, at most
/// [`DECIDE_HALVINGS`] times (the hull then within rounding of the curve: still past, it counts
/// as past). A decided piece whose hull reaches further than its ends is also halved until the
/// two agree to a thousandth, at most [`OFF_HALVINGS`] times. Each piece's rounding
/// ([`off_rounding`], a proved bound) is counted: decisions are taken only where it can't change
/// them, and it is added to the answer. So the answer is never less than the spans' farthest
/// point, at most `within` when they are within it by more than their rounding, and never more
/// than their control points' farthest plus that rounding: a curve flat in the plane, its
/// control points in it, is its rounding at once (about 1e-14 of its size). `None` for a span
/// that is not finite.
#[must_use]
pub fn farthest_off(spans: &[PathSpan], plane: &Plane, within: f64) -> Option<f64> {
    let normal = plane_normal(plane);
    let mut most: f64 = 0.0;
    for span in spans {
        for piece in span_beziers(span)? {
            // A rational quadratic in standard form (end weights one, the same curve): its
            // halves' hulls close on the curve whatever its weights were (with weights 1,
            // 1e-30, 1e-60 the parameter crowds to one end, and halving never reached the
            // rest).
            let piece = match standard(&piece) {
                Some(PathSpan::Bezier(even)) => even,
                _ => piece,
            };
            let rounding = off_rounding(&piece, plane.origin)?;
            most = most.max(hull_off(
                piece.ctrl(),
                plane.origin,
                normal,
                within,
                rounding,
                0,
            )?);
        }
    }
    Some(most)
}

/// How many times [`farthest_off`] halves a decided piece at most, to bring its hull to its ends.
const OFF_HALVINGS: u32 = 8;

/// How many times [`farthest_off`] halves a piece at most to decide it against its limit: the
/// hull of a piece halved this often is within 4^-40 of its curve, relative to its size.
const DECIDE_HALVINGS: u32 = 40;

/// The most rounding can move a distance [`hull_off`] computes for `piece` (in standard form, its
/// weights positive) from the true distance of the control point it stands for: γ(2 n d + 12)
/// (|p|max + |origin|), n its degree and d = [`DECIDE_HALVINGS`] the deepest halving. De
/// Casteljau with positive weights adds at most γ(2n) per halving relative to Σ |bᵢ| Bᵢ(t),
/// which for both the weight and the weighted point is the exact value's own size (w(t), and
/// w(t) |p|max at most); projecting divides by w (γ(2) more with the weight's error), the
/// standard form's weight is within 3 u (γ(3) on points no farther than |p|max), and the
/// distance (p − o)·n adds γ(5) on |p| + |o|: 2 n d + 12 in all. `None` for a control point
/// that is not finite.
fn off_rounding(piece: &SpaceBezier, origin: Vec3) -> Option<f64> {
    let far = piece
        .ctrl()
        .iter()
        .map(|q| q.project().map(crate::vec_geom::Vec3Geom::len))
        .collect::<Option<Vec<f64>>>()?
        .into_iter()
        .fold(0.0, f64::max);
    let n = piece.ctrl().len().saturating_sub(1) as f64;
    Some(gamma(2.0 * n * f64::from(DECIDE_HALVINGS) + 12.0) * (far + origin.len()))
}

/// The farthest the hull of `ctrl` reaches from the plane through `origin` square to `normal`,
/// with `rounding` ([`off_rounding`]) added, so never less than the curve's: halved
/// ([`farthest_off`]) where it may reach past `within` and its ends may not, or further than its
/// ends do; `depth` halvings so far.
fn hull_off(
    ctrl: &[HPoint],
    origin: Vec3,
    normal: Vec3,
    within: f64,
    rounding: f64,
    depth: u32,
) -> Option<f64> {
    let off = ctrl
        .iter()
        .map(|q| q.project().map(|p| (p - origin).dot(normal).abs()))
        .collect::<Option<Vec<f64>>>()?;
    let hull = off.iter().copied().fold(0.0, f64::max);
    let ends = off
        .first()
        .copied()
        .unwrap_or(0.0)
        .max(off.last().copied().unwrap_or(0.0));
    // Decided where rounding can't change the answer: within with the rounding added, or an
    // end past with it taken off.
    let decided = hull + rounding <= within || ends - rounding > within;
    let agreed = hull - ends <= 1e-3 * hull;
    // A hull within rounding of its ends can't be brought closer by halving: undecided, it
    // counts as past (a curve within the limit by less than its rounding can't be told from
    // one past it), and halving it would only split it 2^40 ways.
    let settled = hull - ends <= rounding;
    if depth >= DECIDE_HALVINGS || settled || (decided && (agreed || depth >= OFF_HALVINGS)) {
        return Some(hull + rounding);
    }
    let (left, right) = split(ctrl, 0.5);
    let half = |c: &[HPoint]| hull_off(c, origin, normal, within, rounding, depth + 1);
    Some(half(&left)?.max(half(&right)?))
}

/// How far `spans` reach from `origin` along the unit `toward`: the most `(p - origin) . toward`
/// over their points, never less, and more by no more than the rounding of their pieces. Each
/// span as rational Bézier pieces (an arc's as its conics, a rational quadratic in standard form
/// as in [`farthest_off`]), each in the hull of its control points, which its points reach no
/// further than. A piece whose hull reaches further than the farthest end of a piece found so far
/// (a point on the curves) by more than its rounding ([`off_rounding`]) is halved, until that
/// holds or [`DECIDE_HALVINGS`] halvings down, where its hull is within 4^-40 of its curve
/// relative to its size: what is left of it is its hull with the rounding added. Exact for any
/// curve the halvings settle, so a decision taken on the answer holds for the curves whatever
/// lies between samples of them. A piece is halved no more than [`DECIDE_HALVINGS`] times its
/// number of control points in all (it reaches farthest at no more places than that); past that
/// the rest of it is its hull. `None` for a span that is not finite.
#[must_use]
pub fn farthest_along(spans: &[PathSpan], origin: Vec3, toward: Vec3) -> Option<f64> {
    let mut pieces = Vec::new();
    let mut found = f64::NEG_INFINITY;
    for span in spans {
        for piece in span_beziers(span)? {
            let piece = match standard(&piece) {
                Some(PathSpan::Bezier(even)) => even,
                _ => piece,
            };
            let rounding = off_rounding(&piece, origin)?;
            let along = reach_along(piece.ctrl(), origin, toward)?;
            found = found.max(along.ends);
            pieces.push((piece, rounding));
        }
    }
    let mut most = f64::NEG_INFINITY;
    for (piece, rounding) in &pieces {
        let mut left = DECIDE_HALVINGS.saturating_mul(u32::try_from(piece.ctrl().len()).ok()?);
        let hull = hull_along(
            piece.ctrl(),
            origin,
            toward,
            *rounding,
            0,
            (&mut found, &mut left),
        )?;
        most = most.max(hull);
    }
    most.is_finite().then_some(most)
}

/// What control points reach along a direction ([`reach_along`]).
struct Along {
    /// The most of them.
    hull: f64,
    /// The more of the two ends, points on the curve.
    ends: f64,
}

/// What the control points `ctrl` reach along `toward` from `origin`; `None` where one is not
/// finite.
fn reach_along(ctrl: &[HPoint], origin: Vec3, toward: Vec3) -> Option<Along> {
    let along = ctrl
        .iter()
        .map(|q| q.project().map(|p| (p - origin).dot(toward)))
        .collect::<Option<Vec<f64>>>()?;
    let hull = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let ends = along.first().copied()?.max(along.last().copied()?);
    (hull.is_finite() && ends.is_finite()).then_some(Along { hull, ends })
}

/// The farthest the piece `ctrl` reaches along `toward` from `origin`, never less, for
/// [`farthest_along`]: its hull with `rounding` added once nothing of it can reach further than
/// `found` (the farthest point found on the curves, raised by its ends) by more than the
/// rounding, else the farther of its halves', `depth` halvings so far and `left` more allowed.
fn hull_along(
    ctrl: &[HPoint],
    origin: Vec3,
    toward: Vec3,
    rounding: f64,
    depth: u32,
    (found, left): (&mut f64, &mut u32),
) -> Option<f64> {
    let Along { hull, ends } = reach_along(ctrl, origin, toward)?;
    *found = found.max(ends);
    if hull - *found <= rounding || depth >= DECIDE_HALVINGS || *left == 0 {
        return Some(hull + rounding);
    }
    *left = left.saturating_sub(1);
    let (first, second) = split(ctrl, 0.5);
    let a = hull_along(
        &first,
        origin,
        toward,
        rounding,
        depth + 1,
        (&mut *found, &mut *left),
    )?;
    let b = hull_along(&second, origin, toward, rounding, depth + 1, (found, left))?;
    Some(a.max(b))
}

/// Whether `points` (a curve known only as its points) lie on the line through the first and
/// the last of them, each within 1e-9 of their span: then the chords between them are the
/// curve. Two points always do; points all in one place, or not finite, do not.
#[must_use]
pub fn points_on_one_line(points: &[Vec3]) -> bool {
    let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
        return false;
    };
    let len = a.dist(b);
    if !(len > 0.0 && len.is_finite()) {
        return false;
    }
    let along = (b - a) * (1.0 / len);
    points
        .iter()
        .all(|p| p.dist(a + along * (*p - a).dot(along)) <= 1e-9 * len)
}

/// Which of `curves` close round something inside the closed loop `outline`, as holes in it would:
/// their places in `curves`, in order. Every curve and the outline are given by points along them.
/// Two ends within `join` meet. A curve with an end that meets no other, a tail on a loop or a line
/// across the outline, closes nothing and is left out, whatever order the curves come in. So do
/// curves that only lead to and fro on one another, as a line drawn twice does ([`encloses`]).
///
/// `outline` need not be flat, nor near the curves: only where they lie as seen in a direction
/// counts, however far over or under it they are. A hole of a flat loop stays where it is when an
/// edit moves or bends the loop alone. Two directions are looked in: square to the outline's vector
/// area, and square to each plane that two of the curves that meet lie in, where the outline leans
/// less than 60° to it ([`LEAST_FACING`]). In the second a flat ring left behind by an outline
/// moved square to it is inside for as long as it was a hole, also where the outline leans so far
/// that the ring sticks out of it in the first. Farther round, the outline is seen from its side: a
/// ring that stands upright beside it would lie within what is seen of it, and is no hole.
///
/// Curves that lie wholly on the outline, as seen, are another such outline and no hole. Only the
/// curves wholly inside are followed round, so what joins a loop inside to one outside does not
/// hide it. A curve is the lines between its points, and inside where all of them are: a line
/// between two points inside a U that crosses its notch is not. `near` is how near a curve is to the
/// outline, or to another curve, to count as on it. Give the points of a curve, and of the outline,
/// closer to it than that: what lies between a curved side and its chords is outside.
///
/// `cancelled` is asked before each curve is looked at, and before each end whose neighbours are
/// looked for.
///
/// # Errors
/// [`Cancelled`] once `cancelled` says so.
pub fn loops_inside(
    outline: &[Vec3],
    curves: &[Vec<Vec3>],
    join: f64,
    near: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<usize>, Cancelled> {
    let ring: Ring<Vec3> = outline.iter().copied().collect();
    let Some(normal) = ring.area_vector().normalized() else {
        return Ok(Vec::new());
    };
    let all: Vec<usize> = (0..curves.len()).collect();
    let mut out: BTreeSet<usize> =
        seen_inside(outline, normal, curves, &all, [join, near], cancelled)?
            .into_iter()
            .collect();
    for group in closed_groups(curves, &all, join, cancelled)? {
        // Another direction only adds curves of the group: none where all are found.
        if group.iter().all(|k| out.contains(k)) {
            continue;
        }
        for plane in planes_of(curves, &group, normal, join, cancelled)? {
            out.extend(seen_inside(
                outline,
                plane,
                curves,
                &group,
                [join, near],
                cancelled,
            )?);
        }
    }
    Ok(out.into_iter().collect())
}

/// Those of the curves `of` that close round something inside `outline`, all seen along `normal`
/// ([`loops_inside`], whose `join` and `near` are given together).
fn seen_inside(
    outline: &[Vec3],
    normal: Vec3,
    curves: &[Vec<Vec3>],
    of: &[usize],
    [join, near]: [f64; 2],
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<usize>, Cancelled> {
    let origin = outline.first().copied().unwrap_or(Vec3::ZERO);
    let x = normal.any_perp();
    let y = normal.cross(x);
    let flat = |p: &Vec3| Vec2::new((*p - origin).dot(x), (*p - origin).dot(y));
    let around: Ring<Vec2> = outline.iter().map(flat).collect();
    let mut inside = Vec::new();
    let mut off = BTreeSet::new();
    for &k in of {
        if cancelled() {
            return Err(Cancelled);
        }
        let line: Vec<Vec2> = curves.get(k).into_iter().flatten().map(flat).collect();
        if let Some(leaves) = kept_inside(&line, &around, near) {
            inside.push(k);
            if leaves {
                off.insert(k);
            }
        }
    }
    let mut out = Vec::new();
    for group in closed_groups(curves, &inside, join, cancelled)? {
        if group.iter().any(|k| off.contains(k))
            && encloses(curves, &group, [join, near], cancelled)?
        {
            out.extend(group);
        }
    }
    Ok(out)
}

/// Whether the curves `of`, which meet one another and have no loose end ([`closed_groups`]), go round
/// something: not where every way round them leads back along itself, as over a line drawn twice.
///
/// Every way round is made of the ones that a tree of the curves and one curve more close, so
/// those are looked at. One goes round something where it has an area of its own in space, wider
/// than `near` along its length. One without (a figure of eight has none either) does where the rest of it
/// never leads back along some part of it in space: some line through that part misses all the rest, or
/// meets only what runs the same way, as where the figure is run through twice, and seen along that line
/// the loop goes round whatever is on one side of the part. In space, and not as the outline is looked
/// at, since a figure of eight that stands upright to it is seen as a line there and back.
fn encloses(
    curves: &[Vec<Vec3>],
    of: &[usize],
    [join, near]: [f64; 2],
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, Cancelled> {
    let joints = joints(curves, of, join, cancelled)?;
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, [a, b]) in joints.iter().enumerate() {
        beside.entry(*a).or_default().push(i);
        beside.entry(*b).or_default().push(i);
    }
    // The tree: how each joint is reached from the first, by which curve and from which joint.
    let mut from: BTreeMap<usize, Option<(usize, usize)>> = BTreeMap::new();
    let mut in_tree = vec![false; joints.len()];
    let mut next: Vec<usize> = joints.first().map(|[a, _]| *a).into_iter().collect();
    from.extend(next.iter().map(|a| (*a, None)));
    while let Some(at) = next.pop() {
        for &i in beside.get(&at).into_iter().flatten() {
            let Some(&[a, b]) = joints.get(i) else {
                continue;
            };
            let to = if a == at { b } else { a };
            if let Entry::Vacant(new) = from.entry(to) {
                new.insert(Some((i, at)));
                next.push(to);
                if let Some(used) = in_tree.get_mut(i) {
                    *used = true;
                }
            }
        }
    }
    // The curves from a joint back to the first one, each with whether it is run from its start.
    let back = |mut at: usize| {
        let mut way = Vec::new();
        while let Some(Some((i, to))) = from.get(&at).copied() {
            way.push((i, joints.get(i).is_some_and(|[a, _]| *a == at)));
            at = to;
        }
        way
    };
    for (i, [a, b]) in joints.iter().enumerate() {
        if in_tree.get(i) == Some(&true) {
            continue;
        }
        if cancelled() {
            return Err(Cancelled);
        }
        let (mut home, mut out) = (back(*b), back(*a));
        while home.last().is_some() && home.last() == out.last() {
            home.pop();
            out.pop();
        }
        let out = out.into_iter().rev().map(|(k, on)| (k, !on));
        let mut round: Vec<Vec3> = Vec::new();
        for (k, on) in std::iter::once((i, true)).chain(home).chain(out) {
            let points = of.get(k).and_then(|k| curves.get(*k)).into_iter().flatten();
            if on {
                round.extend(points);
            } else {
                round.extend(points.rev());
            }
        }
        let round: Ring<Vec3> = round.into_iter().collect();
        let length: f64 = round.edges().map(|(p, q)| p.dist(*q)).sum();
        if round.area_vector().len() > near * length || partly_one_way(&round, near, cancelled)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether part of a side of `round` is farther than `near` from all its other sides that do not run the
/// same way. Those within 60° of its own way do; a side across it, as the short one that closes the gap
/// between two curves that meet, does not. A part run over twice one way and once back is not told
/// from one run over there and back.
fn partly_one_way(
    round: &Ring<Vec3>,
    near: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, Cancelled> {
    let sides: Vec<Side> = round.edges().map(|(a, b)| Side::new(*a, *b)).collect();
    for (i, side) in sides.iter().enumerate() {
        if cancelled() {
            return Err(Cancelled);
        }
        let others = sides.iter().enumerate();
        let others = others.filter(|(k, other)| *k != i && !side.runs_with(other));
        let mut at = 0.0_f64;
        for (from, to) in parts_near(side, others.map(|(_, s)| s), near) {
            if from > at {
                return Ok(true);
            }
            at = at.max(to);
        }
        if at < 1.0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The line between two points, and the box round it.
struct Side {
    ends: [Vec3; 2],
    bounds: Aabb3,
}

impl Side {
    fn new(a: Vec3, b: Vec3) -> Side {
        Side {
            ends: [a, b],
            bounds: [a, b].into_iter().collect(),
        }
    }

    /// Whether `other` runs within 60° of the way this one does. A side of no length runs no way.
    fn runs_with(&self, other: &Side) -> bool {
        let way = |side: &Side| {
            let [a, b] = side.ends;
            b - a
        };
        let (own, its) = (way(self), way(other));
        own.dot(its) > 0.5 * own.len() * its.len()
    }
}

/// The parts of `line` within `near` of one of `sides`, as shares of it, by where they start.
fn parts_near<'a>(
    line: &Side,
    sides: impl Iterator<Item = &'a Side>,
    near: f64,
) -> Vec<(f64, f64)> {
    let here = line.bounds.inflated(near);
    let mut parts: Vec<(f64, f64)> = sides
        .filter(|side| side.bounds.meets(&here))
        .filter_map(|side| part_near(line.ends, side.ends, near))
        .collect();
    parts.sort_by(|(s, _), (t, _)| s.total_cmp(t));
    parts
}

/// Whether the lines between the points `line` are anywhere off the sides of the ring `around`, by
/// more than `near`: `None` where they are outside it there, `Some(false)` where they never are off.
///
/// The part of a line within `near` of a side of the ring is one stretch of it ([`part_near`]). What
/// no side is near is crossed by none, so all of such a gap is inside the ring or outside with its
/// middle, and so is the next line's start where the gap runs on over the point between them.
fn kept_inside(line: &[Vec2], around: &Ring<Vec2>, near: f64) -> Option<bool> {
    let side = |a: Vec2, b: Vec2| Side::new(a.extend(0.0), b.extend(0.0));
    let whole: Aabb3 = line.iter().map(|p| p.extend(0.0)).collect();
    let whole = whole.inflated(near);
    let sides: Vec<Side> = around
        .edges()
        .map(|(a, b)| side(*a, *b))
        .filter(|side| side.bounds.meets(&whole))
        .collect();
    let mut leaves = false;
    let mut runs_on = false;
    for (&p, &q) in line.iter().zip(line.iter().skip(1)) {
        let parts = parts_near(&side(p, q), sides.iter(), near);
        let mut at = 0.0_f64;
        for (from, to) in parts.into_iter().chain([(1.0, 1.0)]) {
            let gap = from > at;
            if gap {
                let known = runs_on && at == 0.0;
                if !known && !around.contains_nonzero(p + (q - p) * (0.5 * (at + from))) {
                    return None;
                }
                leaves = true;
            }
            runs_on = gap;
            at = at.max(to);
        }
    }
    Some(leaves)
}

/// The part of the line from `p` to `q`, as shares of it from 0 to 1, within `r` of the line from
/// `a` to `b`: one stretch, as what is within `r` of a line is convex (a ball about each end and the
/// cylinder between them). `None` where no part is.
fn part_near([p, q]: [Vec3; 2], [a, b]: [Vec3; 2], r: f64) -> Option<(f64, f64)> {
    let all = (f64::NEG_INFINITY, f64::INFINITY);
    let (d, side) = (q - p, b - a);
    // Where m + t · d is no longer than `r`.
    let short = |m: Vec3, d: Vec3| {
        let l2 = d.len2();
        if l2 <= 0.0 {
            return (m.len() <= r).then_some(all);
        }
        let t = -m.dot(d) / l2;
        let left = r * r - (m + d * t).len2();
        (left >= 0.0).then(|| (t - (left / l2).sqrt(), t + (left / l2).sqrt()))
    };
    // Where at + t · by is from 0 to `high`.
    let between = |at: f64, by: f64, high: f64| {
        if by == 0.0 {
            return (0.0..=high).contains(&at).then_some(all);
        }
        let (s, t) = (-at / by, (high - at) / by);
        Some((s.min(t), s.max(t)))
    };
    let cylinder = || {
        let l = side.len();
        if l <= 0.0 {
            return None;
        }
        let (along, m) = (side * (1.0 / l), p - a);
        let beside = between(m.dot(along), d.dot(along), l)?;
        let close = short(along.cross(m), along.cross(d))?;
        let (from, to) = (beside.0.max(close.0), beside.1.min(close.1));
        (from <= to).then_some((from, to))
    };
    let (from, to) = [short(p - a, d), short(p - b, d), cylinder()]
        .into_iter()
        .flatten()
        .reduce(|(s, t), (u, v)| (s.min(u), t.max(v)))?;
    let (from, to) = (from.max(0.0), to.min(1.0));
    (from <= to).then_some((from, to))
}

/// The unit normals of the planes in which two of the curves `of` that meet lie, or one that
/// closes, each once: every flat loop of them has two neighbours not on one line, or is one curve.
/// Only those within 60° of the unit vector `facing` or its opposite ([`LEAST_FACING`]).
fn planes_of(
    curves: &[Vec<Vec3>],
    of: &[usize],
    facing: Vec3,
    join: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Vec3>, Cancelled> {
    let ends = |k: usize| {
        let c = curves.get(k).map_or(&[][..], Vec::as_slice);
        [c.first().copied(), c.last().copied()]
    };
    let meet = |a: Option<Vec3>, b: Option<Vec3>| a.zip(b).is_some_and(|(a, b)| a.dist(b) <= join);
    let mut out: Vec<Vec3> = Vec::new();
    for (i, &k) in of.iter().enumerate() {
        if cancelled() {
            return Err(Cancelled);
        }
        for &l in of.get(i..).unwrap_or_default() {
            let ([a, b], [c, d]) = (ends(k), ends(l));
            let joined = if k == l {
                meet(a, b)
            } else {
                meet(a, c) || meet(a, d) || meet(b, c) || meet(b, d)
            };
            if !joined {
                continue;
            }
            let points = move || {
                [k, l]
                    .into_iter()
                    .filter_map(move |k| curves.get(k))
                    .flatten()
            };
            if let Some(n) = plane_through(points, join)
                && n.dot(facing).abs() > LEAST_FACING
                && out.iter().all(|m| m.cross(n).len() > PARALLEL)
            {
                out.push(n);
            }
        }
    }
    Ok(out)
}

/// The unit normal of the plane through the first of `points`, the one farthest from it and the
/// one farthest from the line through those two: theirs, where they lie in one. `None` where they
/// all lie within `join` of a line.
fn plane_through<'a, I: Iterator<Item = &'a Vec3>>(
    points: impl Fn() -> I,
    join: f64,
) -> Option<Vec3> {
    let a = *points().next()?;
    let far = |of: &dyn Fn(Vec3) -> f64| {
        points()
            .copied()
            .map(|p| (of(p), p))
            .max_by(|(d, _), (e, _)| d.total_cmp(e))
    };
    let (_, b) = far(&|p| p.dist(a))?;
    let along = (b - a).normalized()?;
    let (off, c) = far(&|p| along.cross(p - a).len())?;
    if off <= join {
        return None;
    }
    along.cross(c - a).normalized()
}

/// The joint each end of the curves `of` is at, its start's and its end's, each joint by a number of its
/// own: ends within `join` of each other are at one joint, and so are ends that others between them
/// lead to. A curve of one point, or with a point that is not finite, has two joints to itself.
fn joints(
    curves: &[Vec<Vec3>],
    of: &[usize],
    join: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<[usize; 2]>, Cancelled> {
    let ends: Vec<[f64; 3]> = of
        .iter()
        .map(|k| curves.get(*k).map_or(&[][..], Vec::as_slice))
        .flat_map(|c| {
            let whole = c.len() > 1 && c.iter().all(|p| p.is_finite());
            [c.first(), c.last()].map(|p| match p {
                Some(p) if whole => (*p).into(),
                _ => [f64::NAN; 3],
            })
        })
        .collect();
    // Asked before each end, and the look for ends that meet is over once it says so.
    let go_on = || if cancelled() { Err(Cancelled) } else { Ok(()) };
    let at = groups_within_or_stop(&ends, join, |_, _| true, go_on)?;
    Ok(at.as_chunks::<2>().0.to_vec())
}

/// The curves `of` among `curves` that have no loose end and lead to none ([`loops_inside`]), those that
/// meet one another together, each group and the groups in the order of `of`.
fn closed_groups(
    curves: &[Vec<Vec3>],
    of: &[usize],
    join: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Vec<usize>>, Cancelled> {
    let joints = joints(curves, of, join, cancelled)?;
    // The curves at each joint: one that starts and ends there twice.
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); joints.len().saturating_mul(2)];
    for (i, ends) in joints.iter().enumerate() {
        for joint in ends {
            if let Some(there) = at.get_mut(*joint) {
                there.push(i);
            }
        }
    }
    // A curve with a loose end closes nothing, nor does what only it held: taken off until every
    // end left is at a joint with another one (its curve's own other end, for a closed curve).
    let mut held: Vec<usize> = at.iter().map(Vec::len).collect();
    let mut left = vec![true; of.len()];
    let one = held.iter().enumerate().filter(|(_, n)| **n == 1);
    let mut loose: Vec<usize> = one.map(|(joint, _)| joint).collect();
    while let Some(joint) = loose.pop() {
        for &i in at.get(joint).into_iter().flatten() {
            match left.get_mut(i) {
                Some(here) if *here => *here = false,
                _ => continue,
            }
            for end in joints.get(i).into_iter().flatten() {
                if let Some(n) = held.get_mut(*end) {
                    *n = n.saturating_sub(1);
                    if *n == 1 {
                        loose.push(*end);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for first in 0..of.len() {
        let mut group = Vec::new();
        let mut next = vec![first];
        while let Some(i) = next.pop() {
            match left.get_mut(i) {
                Some(here) if *here => *here = false,
                _ => continue,
            }
            group.push(i);
            for joint in joints.get(i).into_iter().flatten() {
                // Each joint's curves are looked at once.
                next.extend(at.get_mut(*joint).map(std::mem::take).unwrap_or_default());
            }
        }
        if !group.is_empty() {
            group.sort_unstable();
            out.push(group.iter().filter_map(|i| of.get(*i)).copied().collect());
        }
    }
    Ok(out)
}

/// Closes each joint of the closed loop `segs` (the last segment's end to the first's start
/// too) where the two ends are apart by no more than `within`: the segment after it moved to
/// start where the one before ends, by its first control point (an arc, which has none, the one
/// before moved to end there instead; between two arcs, which have none, a gap of rounding, no
/// wider than [`ARC_JOINT`], is left as it is). `false` when a joint is left open: wider than
/// `within`, wider than [`ARC_JOINT`] between two arcs, or not finite.
#[must_use]
pub fn close_joints(segs: &mut [Seg2], within: f64) -> bool {
    let n = segs.len();
    for i in 0..n {
        let before = (i + n - 1) % n;
        let (Some(end), Some(start)) = (
            segs.get(before).map(Seg2::end),
            segs.get(i).map(Seg2::start),
        ) else {
            return false;
        };
        let gap = end.dist(start);
        if gap == 0.0 {
            continue;
        }
        if gap.is_nan() || gap > within {
            return false;
        }
        let moved = if let Some(moved) = segs.get(i).and_then(|s| with_end(s, end, true)) {
            Some((i, moved))
        } else {
            segs.get(before)
                .and_then(|s| with_end(s, start, false))
                .map(|m| (before, m))
        };
        match moved {
            Some((k, m)) => match segs.get_mut(k) {
                Some(slot) => *slot = m,
                None => return false,
            },
            // Two arcs (or a full circle's own seam), neither of which can move an end: a gap
            // of rounding stays, as the joints of a planar section's arcs do.
            None if gap <= ARC_JOINT => {}
            None => return false,
        }
    }
    true
}

/// The first of `segs` no longer than a joint (1e-6 mm), or of a length that is not finite: one
/// [`close_joints`] drew together to nothing, say (a short line after a gap as long as itself).
/// Decided as a framed span's collapse is ([`collapses`]). `None` when each has a length.
#[must_use]
pub fn short_segment(segs: &[Seg2]) -> Option<usize> {
    segs.iter().position(collapses)
}

/// The widest gap left open between two arcs by [`close_joints`]: the gap a section's curves
/// may have between them (the kernel's chain check).
const ARC_JOINT: f64 = 1e-6;

/// `seg` with its start (`first`) or its end moved to `p`, by the control point there; `None`
/// for an arc.
fn with_end(seg: &Seg2, p: Vec2, first: bool) -> Option<Seg2> {
    let mut s = *seg;
    match &mut s {
        Seg2::Line { a, b } | Seg2::Conic { a, b, .. } => *(if first { a } else { b }) = p,
        Seg2::Cubic { p0, p3, .. } => *(if first { p0 } else { p3 }) = p,
        Seg2::Bezier { n, p: pts } => {
            let k = if first { 0 } else { usize::from(*n) };
            *pts.get_mut(k)? = p;
        }
        Seg2::Arc { .. } => return None,
    }
    Some(s)
}

/// The control points of a closed section's spans, each span's last left out (the next one's
/// first): an arc's as its conics' ([`arc_conics`]).
fn control_ring(spans: &[PathSpan]) -> Option<Vec<Vec3>> {
    let mut ring: Vec<Vec3> = Vec::new();
    for s in spans {
        for piece in in_space(s)? {
            match piece {
                PathSpan::Line { a, .. } => ring.push(a),
                PathSpan::Bezier(b) => {
                    let pts: Vec<Vec3> = b
                        .ctrl()
                        .iter()
                        .map(|q| q.project())
                        .collect::<Option<_>>()?;
                    ring.extend(pts.iter().take(pts.len().saturating_sub(1)));
                }
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle,
                } => {
                    for c in arc_conics(a, center, axis, angle)? {
                        ring.extend(c.ctrl().iter().take(2).filter_map(|q| q.project()));
                    }
                }
                PathSpan::Curve { .. } => return None,
            }
        }
    }
    Some(ring)
}

/// `spans` as spans whose projections into `frame` are plane segments of the same parameter
/// ([`span_in_frame`]): a line; an arc whose axis is square to the frame; an arc that leans to
/// it as rational quadratic pieces of at most a quarter turn; a non-rational Bézier, its weights
/// one; a rational quadratic in standard form (end weights one, the same curve); a planar sketch
/// curve in space as one of these. `None` for a rational span of degree three or more (the plane
/// segments hold none), or a span that is not finite.
#[must_use]
pub fn frame_spans(spans: &[PathSpan], frame: &Plane) -> Option<Vec<PathSpan>> {
    let normal = plane_normal(frame);
    let mut out = Vec::new();
    for s in spans {
        for piece in in_space(s)? {
            match piece {
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle,
                } if axis.cross(normal).len() > PARALLEL => out.extend(
                    arc_conics(a, center, axis, angle)?
                        .into_iter()
                        .map(PathSpan::Bezier),
                ),
                PathSpan::Bezier(b) => out.push(standard(&b)?),
                other => out.push(other),
            }
        }
    }
    Some(out)
}

/// The span `span` (one of [`frame_spans`]) projected into `frame`: the plane segment of its
/// projection, on the same parameter.
#[must_use]
pub fn span_in_frame(span: &PathSpan, frame: &Plane) -> Option<Seg2> {
    let at = |p: Vec3| {
        let d = p - frame.origin;
        Vec2::new(d.dot(frame.x), d.dot(frame.y))
    };
    match *span {
        PathSpan::Line { a, b } => Some(Seg2::Line { a: at(a), b: at(b) }),
        PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } => {
            let normal = plane_normal(frame);
            if axis.cross(normal).len() > PARALLEL {
                return None;
            }
            let c = at(center);
            let r = at(a) - c;
            let turn = if axis.dot(normal) > 0.0 {
                angle
            } else {
                -angle
            };
            Some(Seg2::Arc {
                center: c,
                radius: r.length(),
                start: r.angle(),
                sweep: turn,
            })
        }
        PathSpan::Bezier(b) => {
            let pts: Vec<Vec2> = b
                .ctrl()
                .iter()
                .map(|q| q.project().map(at))
                .collect::<Option<_>>()?;
            match (pts.as_slice(), b.ctrl()) {
                ([a, apex, end], [_, w, _]) => Some(Seg2::Conic {
                    a: *a,
                    apex: *apex,
                    b: *end,
                    w: w.w,
                }),
                _ => bezier(&pts),
            }
        }
        PathSpan::Curve { .. } => None,
    }
}

/// The part of `span` (one of [`frame_spans`]) whose projection is `part`, a piece the matching
/// cut from `given`, the span's projection ([`span_in_frame`]), run either way: the span split at
/// the parameters of `part`'s ends on `given`, exactly, and turned to run as `part` does. A part
/// across the start of a closed arc (a full circle) is taken round it. `None` where an end of
/// `part` lies off `given` (by more than a sketch chain's join tolerance), or `part` has no
/// length on it, or runs across the start of a closed span other than an arc.
#[must_use]
pub fn span_part(span: &PathSpan, given: &Seg2, part: &Seg2) -> Option<PathSpan> {
    // A part lies along its span, its ends on it.
    let off = JOIN + 1e-9 * given.length();
    if given.distance_to(part.start()) > off || given.distance_to(part.end()) > off {
        return None;
    }
    // An open span's part runs the way its ends' parameters do; on a closed one (a full circle,
    // a cubic closed at a corner) they say nothing, and its tangents do ([`closed_way`]).
    let closed = given.start().dist(given.end()) <= 1e-9 * (1.0 + given.length());
    // A part of no length says nothing of where on a closed span it is (its equal ends would
    // read as the whole turn), and an open span's would be refused below.
    if closed && (part.length().is_nan() || part.length() <= JOIN) {
        return None;
    }
    let (t0, t1) = if closed {
        (
            given.closest_param(part.start()),
            given.closest_param(part.end()),
        )
    } else {
        open_part_params(given, part, off)?
    };
    let forward = if closed {
        closed_way(given, part, t0, t1)
    } else {
        t0 <= t1
    };
    let (mut lo, mut hi) = if forward { (t0, t1) } else { (t1, t0) };
    if closed && hi <= lo {
        // An end at the seam is the end there; both there, the whole turn.
        if hi <= END {
            hi = 1.0;
        }
        if lo >= 1.0 - END {
            lo = 0.0;
        }
    }
    let piece = match *span {
        PathSpan::Line { a, b } => (hi - lo > END).then(|| PathSpan::Line {
            a: a.lerp(b, lo),
            b: a.lerp(b, hi),
        })?,
        PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } => {
            // Round the start of a closed arc where the part runs across it.
            let share = if hi > lo {
                hi - lo
            } else if closed {
                hi + 1.0 - lo
            } else {
                return None;
            };
            (share > END && share <= 1.0).then(|| PathSpan::Arc {
                a: rotate_about(a, center, axis, angle * lo),
                center,
                axis,
                angle: angle * share,
            })?
        }
        PathSpan::Bezier(b) => {
            if hi - lo <= END {
                return None;
            }
            let ctrl = b.ctrl();
            let head = if hi < 1.0 {
                split(ctrl, hi).0
            } else {
                ctrl.to_vec()
            };
            let middle = if lo > 0.0 {
                split(&head, lo / hi).1
            } else {
                head
            };
            PathSpan::Bezier(SpaceBezier::new(&middle)?)
        }
        PathSpan::Curve { .. } => return None,
    };
    Some(if forward { piece } else { piece.reversed() })
}

/// Whether `part`, its ends at `t0` and `t1` on the closed segment `given`, runs the way `given`
/// does. Away from the seam each end's tangent is compared with `given`'s there. At the seam the
/// two ends of `given` meet, and they need not leave the same way (a cubic closed at a corner):
/// a part running forward sets off as `given` starts and arrives as it ends, one running back
/// sets off as it ends (turned) and arrives as it starts. The way whose sides the part's ends
/// lie along better is taken; on a smooth seam (a circle's) both readings agree.
fn closed_way(given: &Seg2, part: &Seg2, t0: f64, t1: f64) -> bool {
    let seam = |t: f64| t <= END || t >= 1.0 - END;
    let unit = |v: Vec2| v.normalized().unwrap_or(v);
    let side = |t: f64| unit(given.derivative(t));
    let (leaves, arrives) = (unit(part.start_tangent()), unit(part.end_tangent()));
    let at = |t: f64, there: f64| if seam(t) { there } else { t };
    let ahead = leaves.dot(side(at(t0, 0.0))) + arrives.dot(side(at(t1, 1.0)));
    let back = -leaves.dot(side(at(t0, 1.0))) - arrives.dot(side(at(t1, 0.0)));
    ahead >= back
}

/// The parts of consecutive spans of a section a matched piece runs across, in the order the
/// piece runs: `sources` are the spans (each with its projection into the frame, as
/// [`frame_section`] gives them) in the order the section runs, and `part` is a piece of the
/// frame loop from somewhere on the first to somewhere on the last (or back). With `round`,
/// `sources` are every span of the closed loop, so the piece may set off from any of them: each
/// is tried as the first in turn, and then as the first and the last, for a piece that sets off
/// and arrives inside it. The piece is cut where it crosses from one projection to the next, and
/// each cut is placed on its own span ([`span_part`]). A cut no longer than the joint tolerance
/// (a piece that only touches the next span) is left out. `None` when a cut cannot be placed:
/// the piece does not run across the spans in turn.
#[must_use]
pub fn span_parts(sources: &[(PathSpan, Seg2)], part: &Seg2, round: bool) -> Option<Vec<PathSpan>> {
    if !round {
        return parts_in_turn(sources, part, None);
    }
    let turned = |k: usize| -> Vec<(PathSpan, Seg2)> {
        let (head, tail) = sources.split_at(k);
        tail.iter().chain(head).copied().collect()
    };
    (0..sources.len())
        .find_map(|k| parts_in_turn(&turned(k), part, None))
        .or_else(|| {
            // A piece that sets off and arrives inside one span (the whole loop from the middle
            // of a span) comes round to that span again: its tail first, its head last.
            (0..sources.len()).find_map(|k| {
                let mut again = turned(k);
                again.push(*again.first()?);
                parts_in_turn(&again, part, Some(true))
                    .or_else(|| parts_in_turn(&again, part, Some(false)))
            })
        })
}

/// [`span_parts`] with the spans in the order given, run that way (`forward`) or back from the
/// last; `None` says the way from where the piece starts.
fn parts_in_turn(
    sources: &[(PathSpan, Seg2)],
    part: &Seg2,
    forward: Option<bool>,
) -> Option<Vec<PathSpan>> {
    let (first, last) = (sources.first()?, sources.last()?);
    // The piece runs the section's way when it starts on the first span.
    let forward = forward
        .unwrap_or_else(|| first.1.distance_to(part.start()) <= last.1.distance_to(part.start()));
    let ordered: Vec<&(PathSpan, Seg2)> = if forward {
        sources.iter().collect()
    } else {
        sources.iter().rev().collect()
    };
    // Where the piece crosses each joint, along it.
    let mut cuts = vec![0.0];
    for pair in ordered.windows(2) {
        let [(_, a), _] = pair else { return None };
        let joint = if forward { a.end() } else { a.start() };
        let t = part.closest_param(joint);
        let off = JOIN + 1e-9 * part.length();
        if part.point_at(t).dist(joint) > off || cuts.last().is_some_and(|l| t < *l) {
            return None;
        }
        cuts.push(t);
    }
    cuts.push(1.0);
    let mut out = Vec::with_capacity(ordered.len());
    for (k, (span, given)) in ordered.iter().enumerate() {
        let (t0, t1) = (*cuts.get(k)?, *cuts.get(k + 1)?);
        // A span the piece only touches, at a joint, gives no part.
        if t1 <= t0 {
            continue;
        }
        let cut = part.part(t0, t1);
        if cut.length() <= JOIN {
            continue;
        }
        out.push(span_part(span, given, &cut)?);
    }
    (!out.is_empty()).then_some(out)
}

/// The parts [`span_parts`] gives, end to end, with each run of parts that is one curve in space
/// taken as that curve: arcs of one circle turning the same way as one arc, lines along one line
/// running the same way as one line. Two sections' pieces are lofted point by point at equal
/// parameters, so a piece must be parameterised as the curve it is, not by where the spans it was
/// cut from happened to join: a circle of two arcs seamed at 37° matched to one seamed at 0° has
/// a piece of 0° to 180° made of a part of each arc, and as two arcs joined its parameter runs
/// round the circle otherwise than the other circle's one arc of 0° to 180° does (the loft would
/// leave the cylinder). The next part is the same curve when it starts where the run ends and its
/// circle or line is the run's within the join tolerance of a sketch chain ([`JOIN`]): its centre
/// and radius (or its end's distance from the line) within it, its axis (or direction) the run's
/// within [`PARALLEL`]. A run of arcs takes no more than a whole turn. Other parts stay as they are.
#[must_use]
pub fn one_curve_runs(parts: &[PathSpan]) -> Vec<PathSpan> {
    let mut out: Vec<PathSpan> = Vec::new();
    for part in parts {
        let joined = out.last().and_then(|run| one_curve(run, part));
        match (joined, out.last_mut()) {
            (Some(j), Some(run)) => *run = j,
            _ => out.push(*part),
        }
    }
    out
}

/// `run` followed by `next` as one span, where `next` goes on along `run`'s circle or line
/// ([`one_curve_runs`]).
fn one_curve(run: &PathSpan, next: &PathSpan) -> Option<PathSpan> {
    if run.end().dist(next.start()) > JOIN {
        return None;
    }
    // An arc turning back is the same arc turning forward about the axis turned over.
    let forward = |axis: Vec3, angle: f64| {
        if angle < 0.0 {
            (axis * -1.0, -angle)
        } else {
            (axis, angle)
        }
    };
    match (*run, *next) {
        (PathSpan::Line { a, b }, PathSpan::Line { a: _, b: end }) => {
            let along = (b - a).normalized()?;
            let on = (end - b).normalized()?;
            let off = (end - a) - along * (end - a).dot(along);
            (along.cross(on).len() <= PARALLEL && along.dot(on) > 0.0 && off.len() <= JOIN)
                .then_some(PathSpan::Line { a, b: end })
        }
        (
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            },
            PathSpan::Arc {
                a: a2,
                center: c2,
                axis: x2,
                angle: t2,
            },
        ) => {
            let ((axis, angle), (x2, t2)) = (forward(axis, angle), forward(x2, t2));
            let radius = a.dist(center);
            let same = center.dist(c2) <= JOIN
                && (a2.dist(c2) - radius).abs() <= JOIN
                && axis.cross(x2).len() <= PARALLEL
                && axis.dot(x2) > 0.0;
            let total = angle + t2;
            (same && total <= std::f64::consts::TAU * (1.0 + 1e-12)).then_some(PathSpan::Arc {
                a,
                center,
                axis,
                angle: total.min(std::f64::consts::TAU),
            })
        }
        _ => None,
    }
}

/// A span as rational Bézier pieces in space, end to end: a line as one of degree 1, an arc
/// as quadratic pieces of at most a quarter turn, a Bézier span as itself, a planar curve's
/// span as its curve in space. `None` for a span that is not finite.
#[must_use]
pub fn span_beziers(span: &PathSpan) -> Option<Vec<SpaceBezier>> {
    if !evaluates(span) {
        return None;
    }
    let mut out = Vec::new();
    for piece in in_space(span)? {
        match piece {
            PathSpan::Line { a, b } => out.push(SpaceBezier::new(&[
                HPoint::weighted(a, 1.0),
                HPoint::weighted(b, 1.0),
            ])?),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => out.extend(arc_conics(a, center, axis, angle)?),
            PathSpan::Bezier(b) => out.push(b),
            PathSpan::Curve { .. } => return None,
        }
    }
    Some(out)
}

/// Control points whose hull holds the span: those of its Bézier pieces ([`span_beziers`]).
/// `None` for a span that has none, or whose weights are not all positive (it may leave the hull).
#[must_use]
pub fn span_hull(span: &PathSpan) -> Option<Vec<[f64; 3]>> {
    let pieces = span_beziers(span)?;
    let points = pieces.iter().flat_map(SpaceBezier::ctrl);
    points
        .map(|h| (h.w > 0.0).then(|| h.project().map(<[f64; 3]>::from))?)
        .collect()
}

/// The parameters on the open segment `given` of the ends of `part`, a part of it. A segment that
/// touches itself in the frame has a point at more than one parameter, so each end's candidates
/// are those of [`params_near`]. Of the pairings of those, the one whose part of `given`, run from
/// the start's parameter to the end's, passes through `part`'s points a quarter, half and three
/// quarters along it in that order (within `off`, whatever either is parameterised by) and sets
/// off and arrives the way `part` does: its tangents at both ends not against `part`'s. The order
/// matters where the part is a loop (its ends meet in the frame): the loop run backwards passes
/// through the same points and, where it touches itself at a sharp turn, sets off and arrives
/// nearly as the loop run forwards does; only the order it meets its inside points in tells them
/// apart. `None` when no pairing does: the part cannot be placed on its span.
fn open_part_params(given: &Seg2, part: &Seg2, off: f64) -> Option<(f64, f64)> {
    let (starts, ends) = (
        params_near(given, part.start(), off),
        params_near(given, part.end(), off),
    );
    let inside = [0.25, 0.5, 0.75].map(|t| part.point_at(t));
    for &t0 in &starts {
        for &t1 in &ends {
            if (t1 - t0).abs() <= END {
                continue;
            }
            let along = if t0 <= t1 {
                given.part(t0, t1)
            } else {
                given.part(t1, t0).reversed()
            };
            // Not against (a NaN dot is not against either).
            let not_against = |u: Vec2, v: Vec2| {
                !matches!(u.dot(v).partial_cmp(&0.0), Some(std::cmp::Ordering::Less))
            };
            let along_way = not_against(along.start_tangent(), part.start_tangent())
                && not_against(along.end_tangent(), part.end_tangent());
            if along_way && passes_in_order(&along, &inside, off) {
                return Some((t0, t1));
            }
        }
    }
    None
}

/// The parameters on `seg` of `p` (each within `off`): its closest point, the closest on each
/// eighth of the segment, and the segment's own end it lies on. A segment that touches itself has
/// its points there at more than one parameter, and one closest point would name only one of them.
fn params_near(seg: &Seg2, p: Vec2, off: f64) -> Vec<f64> {
    let mut ts = vec![seg.closest_param(p)];
    let mut add = |t: f64| {
        if seg.point_at(t).dist(p) <= off && !ts.iter().any(|u| (u - t).abs() <= END) {
            ts.push(t);
        }
    };
    for k in 0..8 {
        let (a, b) = (f64::from(k) / 8.0, f64::from(k + 1) / 8.0);
        add(param_of_part(seg, a, b, seg.part(a, b).closest_param(p)));
    }
    for (end, t) in [(seg.start(), 0.0), (seg.end(), 1.0)] {
        if p.dist(end) <= off {
            add(t);
        }
    }
    ts
}

/// Whether `seg` passes through `points` (each within `off`) one after another: each at a
/// parameter past the one before's. Where `seg` touches itself a point has several parameters
/// ([`params_near`]), and the earliest past the one before keeps every later choice open.
fn passes_in_order(seg: &Seg2, points: &[Vec2], off: f64) -> bool {
    let mut last = f64::NEG_INFINITY;
    points.iter().all(|&p| {
        let next = params_near(seg, p, off)
            .into_iter()
            .filter(|&t| t > last && seg.point_at(t).dist(p) <= off)
            .min_by(f64::total_cmp);
        next.map(|t| last = t).is_some()
    })
}

/// The parameter on `given` of the point at `s` on `given.part(a, b)`. A conic's part is in
/// standard form ([`Seg2Geom::part`](crate::profile::Seg2Geom::part)), its parameter a linear
/// fraction of `given`'s: `u = s k / (1 − s + s k)` along `a…b`, `k` the square root of the ratio
/// of `given`'s weight at `a` to its weight at `b`. Every other kind's part runs on `given`'s own
/// parameter.
fn param_of_part(given: &Seg2, a: f64, b: f64, s: f64) -> f64 {
    let u = match *given {
        Seg2::Conic { w, .. } => {
            let weight = |t: f64| (1.0 - t) * (1.0 - t) + 2.0 * w * t * (1.0 - t) + t * t;
            let k = (weight(a) / weight(b)).sqrt();
            if k.is_finite() && k > 0.0 {
                s * k / (1.0 - s + s * k)
            } else {
                s
            }
        }
        _ => s,
    };
    a + (b - a) * u
}

/// Whether the span evaluates: its points finite, a Bézier span's weights positive.
fn evaluates(s: &PathSpan) -> bool {
    let finite = Vec3::is_finite;
    match *s {
        PathSpan::Line { a, b } => finite(a) && finite(b),
        PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } => finite(a) && finite(center) && finite(axis) && angle.is_finite(),
        PathSpan::Bezier(b) => b
            .ctrl()
            .iter()
            .all(|q| q.w > 0.0 && q.project().is_some_and(finite)),
        PathSpan::Curve { plane, seg } => {
            finite(plane.origin) && seg.start().is_finite() && seg.end().is_finite()
        }
    }
}

/// The span as lines, arcs and Bézier spans in space: a planar sketch curve placed by its plane.
fn in_space(s: &PathSpan) -> Option<Vec<PathSpan>> {
    let PathSpan::Curve { plane, seg } = *s else {
        return Some(vec![*s]);
    };
    let w = |p: Vec2| plane_to_world(&plane, p);
    Some(vec![match seg {
        Seg2::Line { a, b } => PathSpan::Line { a: w(a), b: w(b) },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let (s, c) = crate::det::sin_cos(start);
            let normal = plane_normal(&plane);
            PathSpan::Arc {
                a: w(center + Vec2::new(c, s) * radius),
                center: w(center),
                axis: if sweep >= 0.0 { normal } else { normal * -1.0 },
                angle: sweep.abs(),
            }
        }
        // A free-form span placed as `PathSpan::space_bezier` places it.
        Seg2::Conic { .. } | Seg2::Cubic { .. } | Seg2::Bezier { .. } => {
            PathSpan::Bezier(s.space_bezier()?)
        }
    }])
}

/// The arc from `a` turning by `angle` (a negative one turning back) about the unit `axis`
/// through `center` as rational quadratic spans of at most [`CONIC_ANGLE`] each, in standard
/// form: each from its start through the meeting of its end tangents (weight the cosine of half
/// its angle) to its end.
fn arc_conics(a: Vec3, center: Vec3, axis: Vec3, angle: f64) -> Option<Vec<SpaceBezier>> {
    // A turn the other way is the same turn about the axis turned over.
    let (axis, angle) = if angle < 0.0 {
        (axis * -1.0, -angle)
    } else {
        (axis, angle)
    };
    if !(angle.is_finite() && angle > 0.0) {
        return None;
    }
    // An arc of at most a whole turn: four pieces, five where rounding takes it past.
    let n = (angle / CONIC_ANGLE).ceil().max(1.0);
    if n > 5.0 {
        return None;
    }
    let step = angle / n;
    let w = crate::det::cos(0.5 * step);
    (0..n as usize)
        .map(|i| {
            let from = step * i as f64;
            let p0 = rotate_about(a, center, axis, from);
            let p2 = rotate_about(a, center, axis, from + step);
            let mid = rotate_about(a, center, axis, from + 0.5 * step);
            let apex = center + (mid - center) * (1.0 / w);
            SpaceBezier::new(&[
                HPoint::weighted(p0, 1.0),
                HPoint::weighted(apex, w),
                HPoint::weighted(p2, 1.0),
            ])
        })
        .collect()
}

/// The span `b` in a form a plane segment holds on the same parameter: weights one where they
/// are all equal (a line of two points), a rational quadratic in standard form (end weights one:
/// the same curve, its parameter moved), `None` for any other rational span.
fn standard(b: &SpaceBezier) -> Option<PathSpan> {
    let ctrl = b.ctrl();
    let pts: Vec<Vec3> = ctrl.iter().map(|q| q.project()).collect::<Option<_>>()?;
    let first = ctrl.first()?.w;
    let even = ctrl
        .iter()
        .all(|q| (q.w - first).abs() <= 1e-15 * first.abs());
    if let [a, b] = pts.as_slice() {
        return Some(PathSpan::Line { a: *a, b: *b });
    }
    if even {
        let one: Vec<HPoint> = pts.iter().map(|p| HPoint::weighted(*p, 1.0)).collect();
        return SpaceBezier::new(&one).map(PathSpan::Bezier);
    }
    match (pts.as_slice(), ctrl) {
        ([p0, p1, p2], [w0, w1, w2]) => {
            // w1 / √(w0 w2), with the square root of each end weight first: √w0 √w2 is
            // normal whenever both weights are, where w0 w2 can overflow or underflow (weights
            // 1e200, 5e199, 1e200 are 1, ½, 1) and w1 / √w0 can underflow before the second
            // division would bring it back (1e300, 1e-300, 1e-300 have middle weight 1e-300).
            let k = w1.w / (w0.w.sqrt() * w2.w.sqrt());
            (k.is_finite() && k > 0.0).then_some(())?;
            SpaceBezier::new(&[
                HPoint::weighted(*p0, 1.0),
                HPoint::weighted(*p1, k),
                HPoint::weighted(*p2, 1.0),
            ])
            .map(PathSpan::Bezier)
        }
        _ => None,
    }
}
