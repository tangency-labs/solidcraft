//! A multi-section blend: one B-spline surface through ordered cross-sections that leaves the
//! first and the last of them with the continuity their frames ask for.
//!
//! Upstream: none (not in SMLib). SolidCraft's `loft_blend` (`crates/kernel/src/loft_blend.rs`
//! at 52afe21) and the Hermite rows of its `bridge::section`, moved into the kernel so no
//! application builds the surface.
//!
//! | Rust               | Upstream |
//! |--------------------|----------|
//! | [`section_blend`]  | (none; SolidCraft's `loft_blend`) |
//! | [`SectionFrame`]   | (none; SolidCraft's `bridge::Frame`) |
//! | [`EndOrder`]       | (none; SolidCraft's `Continuity`) |
//! | `end_rows` (crate) | (none; the rows of SolidCraft's `bridge::section`) |
//! | `third_derivative` (crate) | (none; SolidCraft's `bridge::third_derivative`) |
//! | [`SectionBlendDefinition`], [`section_blend_surface`] | (none; the face's definition kept, #3140) |
//! | [`section_frames`], [`FrameOptions`] | (none; SolidCraft's `section_frames`, `bridge::frames`) |
//! | [`section_frames_outward`] | (none; the frames leaving each edge outward, for a blend between edges) |
//! | [`point_frames`]   | (none; SolidCraft's `chain_frames`, a section with no face behind it) |
//! | [`open_section_turns`] | (none; SolidCraft's `open_sections`, the turn of each open section) |
//! | [`closed_section_blend`], [`closed_section_blend_surface`] | (none; sections that close smoothly on themselves) |
//! | [`Leg`], [`Stop`], [`leg_lengths`], [`stop_at`], [`stop_frame`] | (none; stations at any arc length of a run of curves) |
//!
//! **The surface.** The sections run along u, each sampled at the same stations along v. Section
//! `i` sits at `u = i / (n - 1)` and the surface passes through every station of it: each
//! control row is interpolated through its stations along v (degree `min(3, stations - 1)`, the
//! kernel's global interpolation at uniform parameters with averaged knots). Along u the knots are
//! clamped and repeated `degree` times at every interior section, so every span is one Bezier.
//! A span's end rows are the Hermite rows (`end_rows`) of its two sections: position, then
//! tangent, curvature and change of curvature as the section holds them, written as the Bezier's
//! leading control rows at the span's parameter interval. The u degree is the largest
//! `c + c' - 1` over the spans (`c`, `c'` the conditions at its two ends); a span with fewer is
//! degree-elevated exactly (by its own row elevation: the rows are vectors of points before any
//! surface exists, so the kernel's surface and single-curve elevations do not fit them).
//!
//! **Closed sections** ([`closed_section_blend`]). Sections that close smoothly on themselves run
//! once round, the last station the first again. Each row along v is then the periodic cubic
//! through its stations ([`solidcore_nurbs::interpolation::closed_curve`]): the surface runs over
//! its seam as over any other station, tangent and curvature along v included. The open fit leaves
//! each end free, so the same stations give a crease at the seam. Sections with a corner at the
//! seam take the open fit, which keeps the corner.
//!
//! **What each section holds (the definition, SolidCraft's).**
//! - The first and the last section hold what their [`EndOrder`] asks (G0 to G3) from the
//!   caller's frames: the tangent `leave * speed`, the curvature `bend * speed^2` and the change
//!   of curvature from `bend_change` (`third_derivative`: only its part square to the tangent
//!   holds the condition, the rest a reparametrisation). The speed is the station's chord to the
//!   neighbouring section `c`, over 3, times `1 + crown`, over the span's interval `1 / (n - 1)`:
//!   `d_u = leave * c / 3 * (1 + crown) * (n - 1)` for `n` sections, so the Bezier's first control
//!   offset is `c (1 + crown) / (3 m)` at span degree `m`. The last section's frames point back
//!   into the blend, so its odd derivatives turn round.
//! - An interior section holds its position and the run's derivatives from finite differences of
//!   the neighbouring sections' stations: the central first and second differences, and a third
//!   (central, or one-sided at the second and the last-but-one section) where four sections
//!   reach. So the joint is C3 in u with four or more sections and C2 with three, at every
//!   station.
//!
//! This is SolidCraft's definition of the blend, not an approximation of another surface: the
//! finite differences are the conditions the surface is built to, not estimates of a curve the
//! sections lie on, and no error against anything is claimed. What is exact: the surface passes
//! through every station; at every station of an end it holds the frames' conditions to rounding;
//! at every station of an interior section the spans on either side agree in their u derivatives
//! up to the order held. Between stations the end and joint curves are the v interpolants of the
//! stations' rows (the interpolation is linear and commutes with evaluation in u), not conditions
//! of their own.
//!
//! **Refused**, naming why: fewer than 2 or more than [`MAX_SECTIONS`] sections; sections of
//! different station counts, or a count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`]; a frame
//! that is not finite, or a `leave` of no length at an end that uses it; a crown outside
//! `-0.9 ..= 3`; two neighbouring sections that meet at a station (no room for a blend there).
//!
//! **The two floors.** Two tests guard divisions, and both refuse; neither adjusts an input or a
//! result to get past them. A tangent's length (an end's `leave`, and the first derivative in
//! `third_derivative`) is divided by: a length that is not finite and positive is refused,
//! never replaced by a default direction. Two neighbouring sections meeting at a station
//! (distance not positive) leave the span there no room: a speed of zero, and no tangent to
//! divide by at the next section; the blend is refused, never nudged apart. Both are exact tests,
//! not SolidCraft's `1e-12` and `1e-9` floors: a chord of `1e-12` is not refused, its speed is
//! about `1e-12` and the end rows collapse onto the section, a valid but degenerate surface.
//!
//! **The definition kept** ([`SectionBlendDefinition`]): the sections, the end orders and crowns,
//! and the motions the net took since it was made, in order. The net is [`section_blend`] of
//! them with each motion applied by [`BSplineSurface::transform`], bit for bit, so a re-certified
//! net is the rebuilt one exactly (bound 0), in any orientation of its parameter square.
//!
//! Deviations: no upstream counterpart. SolidCraft's `1e-12` floor on a tangent's length and its
//! `1e-9` floor on the distance between neighbouring sections are exact tests here (a length that
//! is not positive): what the floors protect is the division, and an exact test protects it
//! without a scale-dependent constant. Its one-sided third difference at the last-but-one section
//! has its sign turned (`f(i-2) - 3 f(i-1) + 3 f(i) - f(i+1)`, the negative of the change of
//! curvature it estimates); here it is the backward difference, exact on a cubic like the other
//! two. Its batched row solves are one solve per row. No
//! recursion.

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::KnotType;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::crv_fit::p1::{interp_given_params, interp_knot_vector};
use crate::nurbs::knots::KnotVector;
use crate::nurbs::math::NOW;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::Brep;

const OP: &str = "sweep::section_blend";

/// Most cross-sections one blend runs through.
pub const MAX_SECTIONS: usize = 50;
/// Fewest stations a cross-section is sampled at (a straight line across it).
pub const MIN_STATIONS: usize = 2;
/// Most stations a cross-section is sampled at.
pub const MAX_STATIONS: usize = 257;

/// One station of a cross-section: its point and, at the first and last section, how the blend
/// leaves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionFrame {
    /// The point.
    pub p: Point3,
    /// The direction the blend leaves in, towards the next section (at the last section, back
    /// into the blend, towards the section before). Its length is ignored.
    pub leave: Vec3,
    /// The curvature vector the blend takes along `leave` (zero for a straight start).
    pub bend: Vec3,
    /// The arc-length derivative of `bend` along `leave`.
    pub bend_change: Vec3,
}

/// The continuity a blend holds at its first or last section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndOrder {
    /// Position.
    G0,
    /// Position and tangent direction.
    G1,
    /// And curvature.
    G2,
    /// And change of curvature.
    G3,
}

impl EndOrder {
    /// The conditions held: 1 to 4 (position, tangent, curvature, change of curvature).
    #[must_use]
    pub const fn conditions(self) -> usize {
        match self {
            Self::G0 => 1,
            Self::G1 => 2,
            Self::G2 => 3,
            Self::G3 => 4,
        }
    }
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The derivatives a section holds along the run at each station: `d[k]` is the `(k + 1)`-th,
/// as many as its conditions less one.
struct Held {
    p: Vec<Point3>,
    d: [Vec<Vec3>; 3],
}

/// The Bezier control rows at one end of a span of degree `m` over the parameter interval
/// `delta`, from the end's position `p` and its derivatives `d` (the first `conditions - 1` of
/// them used), as the span leaves the end (`backward` false: rows `0, 1, ..`) or arrives at it
/// (`backward` true: rows `m, m - 1, ..`, the odd derivatives read the other way): the leading
/// rows of a Bezier whose derivatives at that end are `d`. Row `k` comes back at index `k` from
/// the end.
///
/// # Errors
/// `InvalidInput` for more conditions than the degree carries or than `d` gives.
pub(crate) fn end_rows(
    p: Point3,
    d: &[Vec3],
    conditions: usize,
    m: usize,
    delta: f64,
    backward: bool,
) -> Result<Vec<Point3>> {
    if conditions == 0 || conditions > 4 || conditions > m + 1 || d.len() + 1 < conditions {
        return Err(invalid(
            "a span's end carries more conditions than its degree or its data",
        ));
    }
    #[allow(clippy::cast_precision_loss)] // a degree, at most 32
    let k = m as f64;
    let sign = if backward { -1.0 } else { 1.0 };
    let one = delta / k;
    let two = if m >= 2 {
        delta * delta / (k * (k - 1.0))
    } else {
        0.0
    };
    let three = if m >= 3 {
        delta * delta * delta / (k * (k - 1.0) * (k - 2.0))
    } else {
        0.0
    };
    let mut rows = vec![p];
    if conditions >= 2 {
        let d1 = *d.first().ok_or_else(|| invalid("a missing tangent"))?;
        let q1 = p + d1 * (sign * one);
        rows.push(q1);
        if conditions >= 3 {
            let d2 = *d.get(1).ok_or_else(|| invalid("a missing curvature"))?;
            let q2 = d2 * two + q1 * 2.0 - p;
            rows.push(q2);
            if conditions >= 4 {
                let d3 = *d
                    .get(2)
                    .ok_or_else(|| invalid("a missing change of curvature"))?;
                rows.push(d3 * (sign * three) + q2 * 3.0 - q1 * 3.0 + p);
            }
        }
    }
    Ok(rows)
}

/// The third derivative a curve needs at an end so that the arc-length derivative of its
/// curvature vector is `target`, from its first two derivatives `d1`, `d2` there: only its part
/// square to the tangent holds the condition, the rest is a reparametrisation and is left zero
/// (SolidCraft's `bridge::third_derivative`).
///
/// # Errors
/// `InvalidInput` for a tangent of no length or a result that is not finite.
pub(crate) fn third_derivative(d1: Vec3, d2: Vec3, target: Vec3) -> Result<Vec3> {
    let sigma = d1.length();
    // the floor on the tangent's length, divided by below: refused, never adjusted
    if !(sigma.is_finite() && sigma > 0.0) {
        return Err(invalid(
            "no room for the change of curvature: the tangent has no length",
        ));
    }
    let t = d1 * (1.0 / sigma);
    let tp = d2 * (1.0 / sigma) - d1 * (d1.dot(d2) / (sigma * sigma * sigma));
    let nn = d2 - t * d2.dot(t);
    let r = tp * (-d2.dot(t)) - t * d2.dot(tp);
    let x = (target * det::powi(sigma, 5) - r * (sigma * sigma) + nn * (2.0 * d1.dot(d2)))
        * (1.0 / (sigma * sigma));
    if !(x.x.is_finite() && x.y.is_finite() && x.z.is_finite()) {
        return Err(invalid("the change of curvature is not finite"));
    }
    Ok(x - t * x.dot(t))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// One exact degree elevation of a Bezier net of rows: the same curve in one row more.
fn elevate(rows: &[Vec<Point3>]) -> Vec<Vec<Point3>> {
    let degree = rows.len().saturating_sub(1);
    #[allow(clippy::cast_precision_loss)] // a degree, at most 32
    let up = degree as f64 + 1.0;
    let mut out: Vec<Vec<Point3>> = Vec::new();
    if let Some(first) = rows.first() {
        out.push(first.clone());
    }
    for i in 1..=degree {
        if let (Some(before), Some(here)) = (rows.get(i - 1), rows.get(i)) {
            #[allow(clippy::cast_precision_loss)] // a row index, at most 32
            let a = i as f64 / up;
            out.push(
                before
                    .iter()
                    .zip(here)
                    .map(|(x, y)| *x * a + *y * (1.0 - a))
                    .collect(),
            );
        }
    }
    if let Some(last) = rows.last() {
        out.push(last.clone());
    }
    out
}

/// The blend surface through `sections` (each a cross-section of the same stations, in order),
/// holding `orders[0]` at the first section and `orders[1]` at the last, `crown` scaling how fast
/// it leaves each (`-0.9 ..= 3`, 0 the plain blend). See the module's notes for the definition.
///
/// # Errors
/// `InvalidInput` for the refusals the module names; those of the interpolation and the surface's
/// construction.
pub fn section_blend(
    sections: &[Vec<SectionFrame>],
    orders: [EndOrder; 2],
    crown: [f64; 2],
) -> Result<BSplineSurface> {
    blend(sections, orders, crown, false)
}

/// [`section_blend`] through sections that close smoothly on themselves: the last station of each
/// is its first again, and the surface runs on over that seam with its tangent and curvature along
/// v (the module's notes).
///
/// # Errors
/// As [`section_blend`]; `InvalidInput` for fewer than four stations or a section whose last
/// frame is not its first.
pub fn closed_section_blend(
    sections: &[Vec<SectionFrame>],
    orders: [EndOrder; 2],
    crown: [f64; 2],
) -> Result<BSplineSurface> {
    blend(sections, orders, crown, true)
}

#[allow(clippy::too_many_lines)] // one construction, step by step
fn blend(
    sections: &[Vec<SectionFrame>],
    orders: [EndOrder; 2],
    crown: [f64; 2],
    closed: bool,
) -> Result<BSplineSurface> {
    let run = sections.len();
    if !(2..=MAX_SECTIONS).contains(&run) {
        return Err(invalid("a blend runs through 2 to 50 cross-sections"));
    }
    let samples = sections.first().map_or(0, Vec::len);
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&samples) {
        return Err(invalid("a blend's cross-sections take 2 to 257 stations"));
    }
    if crown
        .iter()
        .any(|c| !(c.is_finite() && (-0.9..=3.0).contains(c)))
    {
        return Err(invalid("a blend's crown is between -0.9 and 3"));
    }
    for section in sections {
        if section.len() != samples {
            return Err(invalid(
                "every cross-section of a blend has the same stations",
            ));
        }
        if section
            .iter()
            .any(|f| !(finite(f.p) && finite(f.leave) && finite(f.bend) && finite(f.bend_change)))
        {
            return Err(invalid("a blend's frame is not finite"));
        }
        if closed && (samples < 4 || section.first() != section.last()) {
            return Err(invalid(
                "a closed cross-section takes at least four stations, the last its first again",
            ));
        }
    }
    let point = |i: usize, s: usize| -> Result<Point3> {
        sections
            .get(i)
            .and_then(|sec| sec.get(s))
            .map(|f| f.p)
            .ok_or_else(|| invalid("a cross-section is missing a station"))
    };
    let frame = |i: usize, s: usize| -> Result<SectionFrame> {
        sections
            .get(i)
            .and_then(|sec| sec.get(s))
            .copied()
            .ok_or_else(|| invalid("a cross-section is missing a station"))
    };
    for i in 0..run - 1 {
        for s in 0..samples {
            // the floor on coincident sections (a zero speed, no tangent to divide by next):
            // refused, never nudged apart
            if point(i, s)?.distance(point(i + 1, s)?) <= 0.0 {
                return Err(invalid(
                    "two neighbouring cross-sections meet at a station: there is no room for a blend",
                ));
            }
        }
    }
    // the conditions at each section: the ends' orders; an interior one four where a fourth
    // section reaches for the third difference, else three
    let mut conditions = vec![3usize; run];
    if let Some(c) = conditions.first_mut() {
        *c = orders[0].conditions();
    }
    if let Some(c) = conditions.last_mut() {
        *c = orders[1].conditions();
    }
    for (i, c) in conditions.iter_mut().enumerate().take(run - 1).skip(1) {
        if i >= 2 || i + 2 < run {
            *c = 4;
        }
    }
    let degree = conditions
        .windows(2)
        .map(|w| match w {
            [a, b] => a + b - 1,
            _ => 0,
        })
        .max()
        .unwrap_or(1)
        .max(1);
    #[allow(clippy::cast_precision_loss)] // at most 50 sections
    let step = 1.0 / (run - 1) as f64;

    // what each section holds along the run
    let mut held: Vec<Held> = Vec::new();
    for (i, &c) in conditions.iter().enumerate() {
        let p: Vec<Point3> = (0..samples).map(|s| point(i, s)).collect::<Result<_>>()?;
        let mut d: [Vec<Vec3>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let first = i == 0;
        let last = i + 1 == run;
        for s in 0..samples {
            let (d1, d2, d3) = if first || last {
                let f = frame(i, s)?;
                let (other, crown_here, sign) = if first {
                    (point(1, s)?, crown[0], 1.0)
                } else {
                    (point(i - 1, s)?, crown[1], -1.0)
                };
                let length = f.leave.length();
                // the floor on the tangent's length, divided by below: refused, never defaulted
                if c >= 2 && !(length.is_finite() && length > 0.0) {
                    return Err(invalid("a blend's leave direction has no length"));
                }
                let leave = if length > 0.0 {
                    f.leave * (1.0 / length)
                } else {
                    f.leave
                };
                // a third of the station's chord to its neighbour, the crown, over the interval
                let speed = f.p.distance(other) / 3.0 * (1.0 + crown_here) / step;
                let d1 = leave * (sign * speed);
                let d2 = f.bend * (speed * speed);
                let d3 = if c >= 4 {
                    // the last section's frames point back into the blend: read it backwards
                    if first {
                        third_derivative(d1, d2, f.bend_change)?
                    } else {
                        third_derivative(-d1, d2, f.bend_change)? * -1.0
                    }
                } else {
                    Vec3::ZERO
                };
                (d1, d2, d3)
            } else {
                let before = point(i - 1, s)?;
                let here = point(i, s)?;
                let after = point(i + 1, s)?;
                let d1 = (after - before) * (1.0 / (2.0 * step));
                let d2 = (after - here * 2.0 + before) * (1.0 / (step * step));
                let d3 = if c >= 4 {
                    let cube = step * step * step;
                    match (i.checked_sub(2), i + 2 < run) {
                        (Some(k), true) => {
                            (point(i + 2, s)? - point(i + 1, s)? * 2.0 + point(i - 1, s)? * 2.0
                                - point(k, s)?)
                                * (1.0 / (2.0 * cube))
                        }
                        (None, true) => {
                            (point(i + 2, s)? - point(i + 1, s)? * 3.0 + here * 3.0 - before)
                                * (1.0 / cube)
                        }
                        // (the backward stencil f(i+1) - 3 f(i) + 3 f(i-1) - f(i-2): SolidCraft's
                        // has its sign turned, see Deviations)
                        (Some(k), false) => {
                            (after - here * 3.0 + before * 3.0 - point(k, s)?) * (1.0 / cube)
                        }
                        (None, false) => {
                            return Err(invalid(
                                "no fourth section for an interior change of curvature",
                            ))
                        }
                    }
                } else {
                    Vec3::ZERO
                };
                (d1, d2, d3)
            };
            if !(finite(d1) && finite(d2) && finite(d3)) {
                return Err(invalid(
                    "a section's derivatives along the run are not finite",
                ));
            }
            let [a, b, e] = &mut d;
            a.push(d1);
            b.push(d2);
            e.push(d3);
        }
        held.push(Held { p, d });
    }

    // the spans' control rows, each elevated to the run's degree; a span's first row is the one
    // before's last
    let mut rows: Vec<Vec<Point3>> = Vec::new();
    for j in 0..run - 1 {
        let (Some(left), Some(right)) = (held.get(j), held.get(j + 1)) else {
            return Err(invalid("a missing section"));
        };
        let (Some(&kl), Some(&kr)) = (conditions.get(j), conditions.get(j + 1)) else {
            return Err(invalid("a missing section"));
        };
        let m = kl + kr - 1;
        let mut span = vec![vec![Point3::ZERO; samples]; m + 1];
        for s in 0..samples {
            let take = |h: &Held| -> Result<(Point3, Vec<Vec3>)> {
                let p = *h.p.get(s).ok_or_else(|| invalid("a missing station"))?;
                let d =
                    h.d.iter()
                        .map(|v| {
                            v.get(s)
                                .copied()
                                .ok_or_else(|| invalid("a missing station"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                Ok((p, d))
            };
            let (pl, dl) = take(left)?;
            let (pr, dr) = take(right)?;
            for (k, q) in end_rows(pl, &dl, kl, m, step, false)?
                .into_iter()
                .enumerate()
            {
                if let Some(slot) = span.get_mut(k).and_then(|r| r.get_mut(s)) {
                    *slot = q;
                }
            }
            for (k, q) in end_rows(pr, &dr, kr, m, step, true)?
                .into_iter()
                .enumerate()
            {
                if let Some(slot) = span.get_mut(m - k).and_then(|r| r.get_mut(s)) {
                    *slot = q;
                }
            }
        }
        while span.len() < degree + 1 {
            span = elevate(&span);
        }
        rows.extend(span.into_iter().skip(usize::from(j > 0)));
    }

    // each row interpolated through its stations along v
    #[allow(clippy::cast_precision_loss)] // at most 257 stations
    let params: Vec<f64> = (0..samples)
        .map(|s| s as f64 / (samples - 1) as f64)
        .collect();
    let degree_v = 3.min(samples - 1);
    let (knots_v, net) = if closed {
        closed_rows(&rows, &params, degree_v)?
    } else {
        let knots_v = interp_knot_vector(&params, degree_v)?;
        let kv = KnotVector::from_slice(&knots_v)?;
        let count_u = rows.len();
        let mut net = vec![Point3::ZERO; count_u * samples];
        for (i, row) in rows.iter().enumerate() {
            let curve = interp_given_params(row, &params, &kv, degree_v)?;
            for (s, c) in curve.cpts().iter().take(samples).enumerate() {
                // (exact tests: NOW is the stored "no weight" mark of a polynomial row, assigned,
                // never computed, and 1.0 an assigned unit weight; any other weight is a weighted
                // point)
                let q = if c.w == NOW || c.w == 1.0 {
                    Point3::new(c.x, c.y, c.z)
                } else {
                    Point3::new(c.x / c.w, c.y / c.w, c.z / c.w)
                };
                if let Some(slot) = net.get_mut(i * samples + s) {
                    *slot = q;
                }
            }
        }
        (knots_v, net)
    };

    // the run's knots: clamped, every interior section `degree` times
    let mut u_knots = vec![0.0];
    let mut u_mults = vec![degree + 1];
    for i in 1..run - 1 {
        #[allow(clippy::cast_precision_loss)] // at most 50 sections
        u_knots.push(i as f64 * step);
        u_mults.push(degree);
    }
    u_knots.push(1.0);
    u_mults.push(degree + 1);
    let (v_knots, v_mults) = unique(&knots_v);
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: degree,
        v_degree: degree_v,
        control_points: &net,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &u_mults,
        v_multiplicities: &v_mults,
        u_knots: &u_knots,
        v_knots: &v_knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        uv_domain: None,
    })
}

/// The knots along v and the net of control rows that run once round: each row the periodic curve
/// through its stations, whose last is its first again.
fn closed_rows(
    rows: &[Vec<Point3>],
    params: &[f64],
    degree_v: usize,
) -> Result<(Vec<f64>, Vec<Point3>)> {
    let mut knots = Vec::new();
    let mut net = Vec::new();
    for row in rows {
        let round: Vec<[f64; 3]> = row
            .iter()
            .take(params.len().saturating_sub(1))
            .map(|p| p.to_array())
            .collect();
        let fit = solidcore_nurbs::interpolation::closed_curve(params, &round, degree_v)
            .map_err(|_| invalid("no closed curve runs through a cross-section's stations"))?;
        net.extend(fit.controls.into_iter().map(Point3::from_array));
        knots = fit.knots;
    }
    Ok((knots, net))
}

/// The reason [`share_corners`] refuses strips that leave in different directions where they meet.
pub const STRIPS_LEAVE_APART: &str =
    "the faces beside the chain leave in different directions where they meet";
/// The reason [`share_corners`] refuses strips that bend differently where they meet.
pub const STRIPS_BEND_APART: &str = "the faces beside the chain bend differently where they meet";
/// The reason [`share_corners`] refuses strips whose bend changes differently where they meet.
pub const STRIPS_BEND_CHANGE_APART: &str =
    "the bend of the faces beside the chain changes differently where they meet";

/// The furthest apart (mm) two strips may put the corner they share, which both read off the same
/// chain at the same share of its length.
const SAME_CORNER: f64 = 1e-6;

/// Rounding in a share of a length, as that of `1 - (1 - s)`.
const SHARE_ROUNDING: f64 = 1e-12;

/// Shares of a length this close are one place: the same break worked out from two chains.
const SAME_SHARE: f64 = 1e-6;

/// Where to cut the cross-sections of a blend into strips side by side, given the shares at which
/// the first and the last section's chain passes from one face to the next (`breaks`, each in its
/// chain's own direction, as [`face_breaks`] gives them) and which sections run the other way
/// than the first (`turned`, one for each section): for each section its parts, in strip order,
/// as shares of its own length in its own direction.
///
/// Ends with as many breaks are cut break by break. Otherwise both are cut at every break of
/// either, and a break at one place on both is one cut. Each end is cut at its own breaks
/// exactly, and the sections between them in proportion.
#[allow(clippy::cast_precision_loss)] // a count of sections
pub fn strip_parts(breaks: [&[f64]; 2], turned: &[bool]) -> Vec<Vec<[f64; 2]>> {
    let last = turned.len().saturating_sub(1);
    // the breaks in strip order
    let ordered = |shares: &[f64], section: usize| -> Vec<f64> {
        if turned.get(section).copied().unwrap_or(false) {
            shares.iter().rev().map(|s| 1.0 - s).collect()
        } else {
            shares.to_vec()
        }
    };
    let (first, end) = (ordered(breaks[0], 0), ordered(breaks[1], last));
    // both ends' breaks in order, those within `same` of one another as one cut
    let merged = |same: f64| -> Vec<[f64; 2]> {
        let mut cuts = Vec::new();
        let (mut a, mut b) = (first.iter().peekable(), end.iter().peekable());
        loop {
            cuts.push(match (a.peek().copied(), b.peek().copied()) {
                (Some(&x), Some(&y)) if (x - y).abs() <= same => {
                    a.next();
                    b.next();
                    [x, y]
                }
                (Some(&x), y) if y.is_none_or(|&y| x < y) => {
                    a.next();
                    [x, x]
                }
                (_, Some(&y)) => {
                    b.next();
                    [y, y]
                }
                _ => return cuts,
            });
        }
    };
    let increasing = |cuts: &[[f64; 2]]| {
        let pairs = cuts.iter().zip(cuts.iter().skip(1));
        pairs.into_iter().all(|(p, q)| p[0] < q[0] && p[1] < q[1])
    };
    let mut cuts: Vec<[f64; 2]> = vec![[0.0, 0.0]];
    if first.len() == end.len() {
        cuts.extend(first.iter().zip(&end).map(|(&a, &b)| [a, b]));
    } else {
        let near = merged(SAME_SHARE);
        // (a face shorter than that share: every break is a cut of its own)
        cuts.extend(if increasing(&near) { near } else { merged(0.0) });
    }
    cuts.push([1.0, 1.0]);
    turned
        .iter()
        .enumerate()
        .map(|(i, &turn)| {
            let at = |[a, b]: [f64; 2]| {
                if i == 0 {
                    a
                } else if i == last {
                    b
                } else {
                    a + (b - a) * (i as f64) / last as f64
                }
            };
            cuts.iter()
                .zip(cuts.iter().skip(1))
                .map(|(&from, &to)| {
                    if turn {
                        [1.0 - at(to), 1.0 - at(from)]
                    } else {
                        [at(from), at(to)]
                    }
                })
                .collect()
        })
        .collect()
}

/// Gives the strips of one blend, side by side along its cross-sections, the same frame where
/// they meet, so that neighbours have the same side curve: `strips[j][i]` is section `i` of strip
/// `j`, and the first station of each strip takes the frame of the last station of the strip
/// before it. The two lie at one place, and at the first and the last section they agree in what
/// that end's order holds ([`EndOrder`]): directions by `angle` degrees at most, and bends
/// and their changes by as much (in radians) over the length `l` to the next section (`|b - b'| l` and
/// `|c - c'| l^2`).
///
/// # Errors
/// `InvalidInput` for strips that do not have the same sections, or that do not carry on from
/// one another where they meet.
pub fn share_corners(
    strips: &mut [Vec<Vec<SectionFrame>>],
    orders: [EndOrder; 2],
    angle: f64,
) -> Result<()> {
    let angle = angle.to_radians();
    let sections = strips.first().map_or(0, Vec::len);
    if sections < 2 || strips.iter().any(|s| s.len() != sections) {
        return Err(invalid(
            "the strips of a blend have the same cross-sections",
        ));
    }
    for j in 1..strips.len() {
        let Some((before, here)) = strips.split_at_mut_checked(j) else {
            continue;
        };
        let (Some(before), Some(here)) = (before.last(), here.first_mut()) else {
            continue;
        };
        for i in 0..sections {
            let end = |i: usize| before.get(i).and_then(|s| s.last()).copied();
            let next = if i + 1 < sections { i + 1 } else { i - 1 };
            let (Some(kept), Some(beyond)) = (end(i), end(next)) else {
                return Err(invalid("a cross-section is missing a station"));
            };
            let Some(corner) = here.get_mut(i).and_then(|s| s.first_mut()) else {
                return Err(invalid("a cross-section is missing a station"));
            };
            let order = if i == 0 {
                orders[0]
            } else if i + 1 == sections {
                orders[1]
            } else {
                EndOrder::G0
            };
            let l = kept.p.distance(beyond.p);
            let holds = order.conditions();
            // written so that a value that is not a number is refused
            let met = kept.p.distance(corner.p) <= SAME_CORNER;
            if !met {
                return Err(invalid("two strips of a blend do not meet at a corner"));
            }
            let lengths = kept.leave.length() * corner.leave.length();
            let apart = [
                (2, kept.leave.cross(corner.leave).length() / lengths),
                (
                    2,
                    if kept.leave.dot(corner.leave) > 0.0 {
                        0.0
                    } else {
                        1.0
                    },
                ),
                (3, kept.bend.distance(corner.bend) * l),
                (4, kept.bend_change.distance(corner.bend_change) * l * l),
            ];
            for (at, by) in apart {
                // written so that a value that is not a number is refused
                if at > holds || by <= angle {
                    continue;
                }
                return Err(invalid(match at {
                    3 => STRIPS_BEND_APART,
                    4 => STRIPS_BEND_CHANGE_APART,
                    _ => STRIPS_LEAVE_APART,
                }));
            }
            *corner = kept;
        }
    }
    Ok(())
}

/// A knot vector as its distinct knots and their multiplicities.
fn unique(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut values: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    for &u in knots {
        match (values.last(), mults.last_mut()) {
            (Some(&last), Some(m)) if last == u => *m += 1,
            _ => {
                values.push(u);
                mults.push(1);
            }
        }
    }
    (values, mults)
}

const OP_RECERTIFY: &str = "sweep::section_blend::SectionBlendDefinition::recertify";

/// How many steps [`folds`] takes over each span of a blend's net: along the run, where one span is
/// all between two sections, and along the sections, where one is all between two stations.
const FOLD_STEPS: [usize; 2] = [32, 8];

/// Whether a blend's net runs over itself: its normals at two neighbouring points of a grid point
/// against each other ([`crate::query::sheet_bend::turned_over`]), [`FOLD_STEPS`] of them to each of
/// its spans, or the check of a body refuses it for a net that doubles back
/// ([`crate::query::sheet_bend::refused_by_the_check`]), so nothing could be made of it. A blend
/// left almost across its support face does where the leaving directions of neighbouring stations
/// cross. Between two stations the net is one polynomial, so a grid in step with them finds a fold
/// as narrow as one station's.
///
/// # Errors
/// `InvalidInput` for a surface without a net; those of the evaluation.
pub fn folds(net: &BSplineSurface) -> Result<bool> {
    use crate::query::sheet_bend::{refused_by_the_check, turned_over};
    let (net, whole, stations) = fold_grid(net)?;
    Ok(turned_over(net, whole, stations)?.is_some()
        || refused_by_the_check(std::slice::from_ref(net))?)
}

/// The least radius a blend's net bends to ([`crate::query::sheet_bend::least_radius`]), at the
/// places [`folds`] looks at; `None` for a flat one.
///
/// # Errors
/// `InvalidInput` for a surface without a net; those of the evaluation.
pub fn least_radius(net: &BSplineSurface) -> Result<Option<f64>> {
    let (net, whole, stations) = fold_grid(net)?;
    crate::query::sheet_bend::least_radius(net, whole, stations)
}

/// The net of a blend with all of its parameters and the grid of [`FOLD_STEPS`] on it.
#[allow(clippy::type_complexity)]
fn fold_grid(
    net: &BSplineSurface,
) -> Result<(&crate::nurbs::srf_basic::Surface, [[f64; 2]; 2], [usize; 2])> {
    let net = net
        .gw_nurb()
        .ok_or_else(|| invalid("a blend without a net"))?;
    let steps =
        |knots: &[f64], per: usize| unique(knots).0.len().saturating_sub(1).max(1) * per + 1;
    let stations = [
        steps(net.u_knots(), FOLD_STEPS[0]),
        steps(net.v_knots(), FOLD_STEPS[1]),
    ];
    let r = net.parameter_bounds();
    Ok((net, [[r.ul, r.ur], [r.vb, r.vt]], stations))
}

/// The share of the direction `leave` that the support face keeps at the middle one of `frames`,
/// read through that face along `leave` ([`section_frames`]): 1 where `leave` runs in the face, 0
/// where it is square to it. 0 without a frame and for a direction of no length.
#[must_use]
pub fn share_in_face(frames: &[SectionFrame], leave: Vec3) -> f64 {
    let middle = frames.get(frames.len() / 2).map(|f| f.leave.unitize());
    match (middle, leave.unitize()) {
        (Some(Ok(kept)), Ok(leave)) => kept.dot(leave),
        _ => 0.0,
    }
}

/// The blend surface through `sections` ([`section_blend`]) as a surface keeping its
/// definition ([`SectionBlendDefinition`]): what a face of the blend carries, and what
/// [`Surface::procedural_blend`] reads back and re-certifies.
///
/// # Errors
///
/// Those of [`section_blend`].
pub fn section_blend_surface(
    sections: Vec<Vec<SectionFrame>>,
    orders: [EndOrder; 2],
    crown: [f64; 2],
) -> Result<Surface> {
    let (definition, net) = SectionBlendDefinition::create(sections, orders, crown)?;
    let mut surface = Surface::from(net);
    surface.set_section_blend_definition(definition);
    Ok(surface)
}

/// [`section_blend_surface`] through sections that close smoothly on themselves
/// ([`closed_section_blend`]).
///
/// # Errors
///
/// Those of [`closed_section_blend`].
pub fn closed_section_blend_surface(
    sections: Vec<Vec<SectionFrame>>,
    orders: [EndOrder; 2],
    crown: [f64; 2],
) -> Result<Surface> {
    let (definition, net) = SectionBlendDefinition::create_closed(sections, orders, crown)?;
    let mut surface = Surface::from(net);
    surface.set_section_blend_definition(definition);
    Ok(surface)
}

/// One motion a blend's net took after it was made: the arguments of the
/// [`BSplineSurface::transform`] it took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// The rotation and move.
    pub rotate_n_move: Axis2Placement,
    /// The scale applied first, about the origin.
    pub scale: Option<Vec3>,
}

/// A section blend's definition, kept on its face's surface (its net): the sections, the end
/// orders and crowns, and the motions the net took since it was made, in order. The net is
/// [`section_blend`] of them with each motion applied by [`BSplineSurface::transform`], bit for
/// bit (bound 0). A motion is kept, not applied to the sections: moving the sections and
/// building again rounds differently from moving the net, so only the replay is exact.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionBlendDefinition {
    sections: Vec<Vec<SectionFrame>>,
    orders: [EndOrder; 2],
    crown: [f64; 2],
    motions: Vec<Motion>,
    closed: bool,
}

impl SectionBlendDefinition {
    /// The blend through `sections` ([`section_blend`]) and its definition, no motion yet.
    ///
    /// # Errors
    ///
    /// Those of [`section_blend`].
    pub fn create(
        sections: Vec<Vec<SectionFrame>>,
        orders: [EndOrder; 2],
        crown: [f64; 2],
    ) -> Result<(Self, BSplineSurface)> {
        let net = section_blend(&sections, orders, crown)?;
        Ok((Self::from_parts(sections, orders, crown, Vec::new()), net))
    }

    /// [`SectionBlendDefinition::create`] through sections that close smoothly on themselves
    /// ([`closed_section_blend`]).
    ///
    /// # Errors
    ///
    /// Those of [`closed_section_blend`].
    pub fn create_closed(
        sections: Vec<Vec<SectionFrame>>,
        orders: [EndOrder; 2],
        crown: [f64; 2],
    ) -> Result<(Self, BSplineSurface)> {
        let net = closed_section_blend(&sections, orders, crown)?;
        let definition = Self::from_parts(sections, orders, crown, Vec::new()).closing(true);
        Ok((definition, net))
    }

    /// A definition from its parts, as a record holds them; not checked here: the rebuild
    /// ([`SectionBlendDefinition::rebuild`]) refuses what [`section_blend`] refuses, and
    /// [`SectionBlendDefinition::recertify`] a net that is not the rebuilt one.
    #[must_use]
    pub const fn from_parts(
        sections: Vec<Vec<SectionFrame>>,
        orders: [EndOrder; 2],
        crown: [f64; 2],
        motions: Vec<Motion>,
    ) -> Self {
        Self {
            sections,
            orders,
            crown,
            motions,
            closed: false,
        }
    }

    /// The same definition, its sections closing smoothly on themselves
    /// ([`closed_section_blend`]) or not.
    #[must_use]
    pub fn closing(self, closed: bool) -> Self {
        Self { closed, ..self }
    }

    /// Whether the sections close smoothly on themselves ([`closed_section_blend`]).
    #[must_use]
    pub const fn closed(&self) -> bool {
        self.closed
    }

    /// The cross-sections, as the blend was made through them (before any motion).
    #[must_use]
    pub fn sections(&self) -> &[Vec<SectionFrame>] {
        &self.sections
    }

    /// The continuity held at the first and the last section.
    #[must_use]
    pub const fn orders(&self) -> [EndOrder; 2] {
        self.orders
    }

    /// The crowns at the first and the last section.
    #[must_use]
    pub const fn crown(&self) -> [f64; 2] {
        self.crown
    }

    /// The motions the net took since it was made, in order.
    #[must_use]
    pub fn motions(&self) -> &[Motion] {
        &self.motions
    }

    /// The net's certified distance from the definition: 0, the net is the rebuilt surface.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        0.0
    }

    /// The net the definition gives: [`section_blend`] of the sections (or
    /// [`closed_section_blend`]), then each motion.
    ///
    /// # Errors
    ///
    /// Those of [`section_blend`] and of the transforms.
    pub fn rebuild(&self) -> Result<BSplineSurface> {
        let mut net = blend(&self.sections, self.orders, self.crown, self.closed)?;
        for m in &self.motions {
            net.transform(&m.rotate_n_move, m.scale)?;
        }
        Ok(net)
    }

    /// Re-certifies `net` against this definition: the net is a B-spline surface, and the
    /// rebuilt surface ([`SectionBlendDefinition::rebuild`]) is it exactly, the same degrees,
    /// knots, control points and weights bit for bit in some orientation of the parameter
    /// square (the swap and reversals a face's net takes). Returns the distance proved, 0.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming what fails; those of the rebuild.
    pub fn recertify(&self, net: &Surface) -> Result<f64> {
        let refuse = |why| SolidError::invalid_input(OP_RECERTIFY, why);
        let SurfaceKind::BSpline(form) = net.kind() else {
            return Err(refuse("a section blend's net is a B-spline surface"));
        };
        let rebuilt = self.rebuild()?;
        match crate::surface::procedural_blend::corner::net_distance(&rebuilt, form) {
            Some(d) if d <= 0.0 => Ok(0.0),
            _ => Err(refuse("a section blend's net is not its definition's")),
        }
    }

    /// Moves the definition with its net (`Transform`): the motion is kept, to be replayed on
    /// the rebuilt surface. Any motion the net takes is followed, a scale that is not uniform
    /// among them: the definition is the blend then its motions, whatever they are.
    pub fn transform(&mut self, rotate_n_move: &Axis2Placement, scale: Option<Vec3>) {
        self.motions.push(Motion {
            rotate_n_move: *rotate_n_move,
            scale,
        });
    }
}

const OP_FRAMES: &str = "sweep::section_blend::section_frames";

fn frames_invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP_FRAMES, reason)
}

/// How an edge chain's frames are read ([`section_frames`]): SolidCraft's conventions, the
/// caller's to pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameOptions {
    /// The stations along the chain, [`MIN_STATIONS`] ..= [`MAX_STATIONS`], at even arc length
    /// (SolidCraft's placement).
    pub stations: usize,
    /// The least length the support face's tangent plane keeps of the unit `leave`, `0 ..= 1`
    /// (SolidCraft's is 0.2): a face whose plane keeps less is not left through.
    pub min_in_plane: f64,
}

/// The frames of a cross-section that is an edge chain of a body: at each station, the chain's
/// point, and the support face's shape read along `leave` there (SolidCraft's `section_frames`,
/// with its rules for the face and the stations passed in as [`FrameOptions`]).
///
/// - The chain is `chain` in order: each edge shares a vertex with the next (the first is
///   turned to run into the second).
/// - The support face is the face bounding every chain edge whose tangent plane, at the first
///   edge's middle, keeps most of the unit `leave`; refused where the most is below
///   `min_in_plane`.
/// - The stations lie at even arc length along the chain (each edge's [`Curve::length`], and its
///   parameter at a length from [`Curve::find_parameter_at_arc_length`]): where the definition is
///   read, not a certified quantity.
/// - At a station `p`, its foot on the face's surface `(u, v)` (by projection), the unit normal
///   `n`, the leave direction `w`, `leave`'s part in the tangent plane made unit, and the
///   parameter direction `(du, dv)` with `S_u du + S_v dv = w`. The surface's own derivatives to
///   third order give the parameter line's exactly: `c' = S_u du + S_v dv`,
///   `c'' = S_uu du^2 + 2 S_uv du dv + S_vv dv^2`,
///   `c''' = S_uuu du^3 + 3 S_uuv du^2 dv + 3 S_uvv du dv^2 + S_vvv dv^3`; `bend` is the curvature
///   vector `(c'' - t (t . c'')) / |c'|^2`, `t` the unit tangent, and `bend_change` its arc-length
///   derivative from `c'''`, each on the spans the line runs into where the station sits on a
///   knot. SolidCraft reads `c'`, `c''`, `c'''` by five-point differences of
///   step a thousandth of the chain: these are those derivatives without the stencils'
///   truncation.
///
/// # Errors
/// `InvalidInput` for stations or `min_in_plane` out of range, a `leave` not finite or of no
/// length, a chain that is empty or does not join end to start, an edge without a curve, no face
/// bounding the whole chain or none keeping `min_in_plane` of `leave`, a `leave` normal to the
/// face at a station, or a surface singular there; those of the lengths, projections and
/// evaluations.
pub fn section_frames(
    k: &crate::kernel::Kernel,
    b: &Brep,
    chain: &[crate::topology::EdgeId],
    leave: Vec3,
    opts: &FrameOptions,
) -> Result<Vec<SectionFrame>> {
    one_part(section_frames_in_parts(k, b, chain, leave, opts, &[WHOLE])?)
}

/// The whole of a chain, as the shares of its length a part lies between.
pub const WHOLE: [f64; 2] = [0.0, 1.0];

/// The frames of the one part asked for.
fn one_part(parts: Vec<Vec<SectionFrame>>) -> Result<Vec<SectionFrame>> {
    parts
        .into_iter()
        .next()
        .ok_or_else(|| frames_invalid("a chain of no length"))
}

/// Refuses a part of a chain that does not run from one share of its length on to a later one.
fn check_part(between: [f64; 2]) -> Result<()> {
    let [from, to] = between;
    if (0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to) && from < to {
        Ok(())
    } else {
        Err(frames_invalid(
            "a part of a chain runs from one share of its length on to a later one, 0 to 1",
        ))
    }
}

/// The share of the length `total` that station `i` of `last + 1` stands at, as a length, on the
/// part `between` of a chain. Two parts that meet at a share have the same station there.
#[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
fn station_length(total: f64, between: [f64; 2], i: usize, last: usize) -> f64 {
    let [from, to] = between;
    if between == WHOLE {
        total * (i as f64) / last as f64
    } else if i == 0 {
        total * from
    } else if i == last {
        total * to
    } else {
        total * (from + (to - from) * (i as f64) / last as f64)
    }
}

/// [`section_frames`] on each of the `parts` of the chain, a part running between two shares of
/// its length (0 its start, 1 its end), the stations at even arc length along the part. A chain
/// that one face bounds has that face for its support in every part. Otherwise a part's support
/// is a face bounding the whole of the run it lies in, between two of the chain's
/// [`face_breaks`], so that all parts in one run have the same.
///
/// # Errors
/// Those of [`section_frames`]; `InvalidInput` for a part that is not in the chain, has no length
/// or passes over a break.
pub fn section_frames_in_parts(
    k: &crate::kernel::Kernel,
    b: &Brep,
    chain: &[crate::topology::EdgeId],
    leave: Vec3,
    opts: &FrameOptions,
    parts: &[[f64; 2]],
) -> Result<Vec<Vec<SectionFrame>>> {
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&opts.stations) {
        return Err(frames_invalid("a section's frames take 2 to 257 stations"));
    }
    if !(opts.min_in_plane.is_finite() && (0.0..=1.0).contains(&opts.min_in_plane)) {
        return Err(frames_invalid(
            "the least in-plane share is between 0 and 1",
        ));
    }
    if !finite(leave) {
        return Err(frames_invalid("a leave direction that is not finite"));
    }
    let leave = leave
        .unitize()
        .map_err(|_| frames_invalid("a leave direction of no length"))?;
    let walk = walk_chain(k, b, chain)?;
    // one face bounding the whole chain needs no lengths before it is picked
    let lengths = if walk.faces.is_empty() {
        Some(leg_lengths(k, &walk.legs)?)
    } else {
        None
    };
    let face_runs = lengths.as_ref().map(|lengths| walk.face_runs(lengths));
    let mut supports = Vec::new();
    for &part in parts {
        check_part(part)?;
        let (faces, middle) = match &face_runs {
            None => (walk.faces.clone(), walk.middle),
            Some(runs) => walk.support_of(k, runs, part)?,
        };
        supports.push(support_face(k, b, &faces, middle, leave, opts)?);
    }
    let lengths = match lengths {
        Some(lengths) => lengths,
        None => leg_lengths(k, &walk.legs)?,
    };
    let mut out = Vec::new();
    for (&part, face) in parts.iter().zip(supports) {
        let surf = crate::topology::face::p2::surface(b, face)?
            .ok_or_else(|| frames_invalid("the support face has no surface"))?;
        let mut frames = Vec::new();
        for s in walk.stations(k, &lengths, opts.stations, part)? {
            frames.push(frame_at(k, surf, s.p, leave, SpanSide::Outgoing)?);
        }
        out.push(frames);
    }
    Ok(out)
}

/// The face of `faces`, all bounding the same edges, that a section leaving along `leave` runs
/// in: the one whose plane at `middle` keeps most of it.
fn support_face(
    k: &crate::kernel::Kernel,
    b: &Brep,
    faces: &[crate::topology::FaceId],
    middle: Point3,
    leave: Vec3,
    opts: &FrameOptions,
) -> Result<crate::topology::FaceId> {
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    let mut best: Option<(f64, crate::topology::FaceId)> = None;
    for &f in faces {
        let Some(surf) = crate::topology::face::p2::surface(b, f)? else {
            continue;
        };
        let Ok(foot) = crate::query::api_queries::surface_closest_point(k, surf, middle) else {
            continue;
        };
        let Some(&uv) = foot.uvs.first() else {
            continue;
        };
        let d = surf.evaluate(
            k,
            uv,
            1,
            1,
            EvaluateFlags {
                non_zero_tangents: false,
                ..EvaluateFlags::default()
            },
        )?;
        let (Some(su), Some(sv)) = (
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) else {
            continue;
        };
        let Ok(n) = su.cross(*sv).unitize() else {
            continue;
        };
        let keeps = (leave - n * leave.dot(n)).length();
        if best.is_none_or(|(s, _)| keeps > s) {
            best = Some((keeps, f));
        }
    }
    let (keeps, face) = best.ok_or_else(|| frames_invalid("no face bounds the whole chain"))?;
    if keeps < opts.min_in_plane {
        return Err(frames_invalid(
            "the leave direction lies in no face at the chain: its tangent plane keeps less than the least asked",
        ));
    }
    Ok(face)
}

/// Where an edge chain passes from one support face to the next: the shares of its length, in
/// order and strictly between 0 and 1, that part it into the fewest runs of edges bounding one
/// face each. Empty when one face bounds the whole chain. Each run takes as many edges as share a
/// face, from the chain's start on.
///
/// # Errors
/// Those of the chain's walk and lengths.
pub fn face_breaks(
    k: &crate::kernel::Kernel,
    b: &Brep,
    chain: &[crate::topology::EdgeId],
) -> Result<Vec<f64>> {
    let walk = walk_chain(k, b, chain)?;
    if !walk.faces.is_empty() {
        return Ok(Vec::new());
    }
    let lengths = leg_lengths(k, &walk.legs)?;
    let runs = walk.face_runs(&lengths);
    Ok(runs.iter().skip(1).map(|run| run.from).collect())
}

/// The frames of a cross-section that is an edge chain of a body, leaving it outward: at each
/// station, the chain's point and the support face's shape read along the face's own direction
/// out across the edge there, so that a blend through the frames continues the face past its
/// edge, whichever side of the face the blend's other end lies on. The outward direction is the
/// edge use's binormal reversed ([`crate::topology::edgeuse::evaluate_binormal`]: square to the
/// edge in the face's tangent plane, into the face); with it as the leave direction, each frame
/// is as [`section_frames`] reads it.
///
/// - The chain and its stations are [`section_frames`]'s.
/// - The support face is the face bounding every chain edge. Where several do (an edge between
///   two faces), it is the one whose outward direction at the first edge's middle runs furthest
///   along `toward` (the direction the blend goes): `toward` only breaks that tie. A face using
///   an edge twice (a seam) is left across its first use.
///
/// # Errors
/// `InvalidInput` for stations out of range, a `toward` not finite or of no length, a chain that
/// is empty or does not join end to start, an edge without a curve, no face bounding the whole
/// chain, a chain edge its support face does not use, or a surface singular at a station; those
/// of the lengths, binormals, projections and evaluations.
pub fn section_frames_outward(
    k: &crate::kernel::Kernel,
    b: &mut Brep,
    chain: &[crate::topology::EdgeId],
    toward: Vec3,
    stations: usize,
) -> Result<Vec<SectionFrame>> {
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
        return Err(frames_invalid("a section's frames take 2 to 257 stations"));
    }
    if !finite(toward) {
        return Err(frames_invalid(
            "a direction towards the blend that is not finite",
        ));
    }
    let toward = toward
        .unitize()
        .map_err(|_| frames_invalid("a direction towards the blend of no length"))?;
    let walk = walk_chain(k, b, chain)?;
    let at = walk.stations(k, &leg_lengths(k, &walk.legs)?, stations, WHOLE)?;
    let (first, middle) = walk.first_middle;
    let faces = walk.faces;
    // the support face: the one leaving furthest along `toward` where several bound the chain
    let mut best: Option<(f64, crate::topology::FaceId)> = None;
    for f in faces {
        let along = outward(k, b, first, f, middle)?.dot(toward);
        if best.is_none_or(|(s, _)| along > s) {
            best = Some((along, f));
        }
    }
    let (_, face) = best.ok_or_else(|| frames_invalid("no face bounds the whole chain"))?;
    let leaves = at
        .iter()
        .map(|s| outward(k, b, s.edge, face, s.t))
        .collect::<Result<Vec<_>>>()?;
    let surf = crate::topology::face::p2::surface(b, face)?
        .ok_or_else(|| frames_invalid("the support face has no surface"))?;
    at.iter()
        .zip(leaves)
        .map(|(s, w)| {
            frame_at(
                k,
                surf,
                s.p,
                w,
                SpanSide::Material {
                    along_in_edge: s.along_in_edge,
                },
            )
        })
        .collect()
}

const OP_POINTS: &str = "sweep::section_blend::point_frames";

/// The frames of a cross-section given by its points in order, the polyline through them: at
/// `stations` stations of even arc length along it, its first and last point included, the
/// station's point, `leave` as given, and no bend. Nothing lies behind such a section for the
/// blend to continue, so it leaves along the run with no curvature to repeat. A point repeating
/// the one before it adds no length.
///
/// # Errors
/// `InvalidInput` for stations out of range, a point or `leave` not finite, or a chain whose
/// length is not positive and finite (fewer than two points, all of them at one place, or a
/// length past the largest float).
pub fn point_frames(points: &[Point3], leave: Vec3, stations: usize) -> Result<Vec<SectionFrame>> {
    point_frames_between(points, leave, stations, WHOLE)
}

/// [`point_frames`] on the part of the polyline `between` two shares of its length (0 its first
/// point, 1 its last), the stations at even arc length along that part.
///
/// # Errors
/// Those of [`point_frames`]; `InvalidInput` for a part that is not in the chain or has no length.
pub fn point_frames_between(
    points: &[Point3],
    leave: Vec3,
    stations: usize,
    between: [f64; 2],
) -> Result<Vec<SectionFrame>> {
    check_part(between)?;
    let invalid = |reason| SolidError::invalid_input(OP_POINTS, reason);
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
        return Err(invalid("a section's frames take 2 to 257 stations"));
    }
    if !finite(leave) {
        return Err(invalid("a leave direction that is not finite"));
    }
    if !points.iter().all(|&p| finite(p)) {
        return Err(invalid("a point that is not finite"));
    }
    let lengths: Vec<f64> = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(a, b)| a.distance(*b))
        .collect();
    let total: f64 = lengths.iter().sum();
    let (Some(&first), Some(&end)) = (points.first(), points.last()) else {
        return Err(invalid("a chain of no length"));
    };
    if !(total.is_finite() && total > 0.0) {
        return Err(invalid("a chain of no length"));
    }
    let (mut walked, mut seg) = (0.0, 0);
    let mut out = Vec::new();
    for i in 0..stations {
        let p = if i == 0 && between[0] <= 0.0 {
            first
        } else if i + 1 == stations && between[1] >= 1.0 {
            end
        } else {
            let want = station_length(total, between, i, stations - 1);
            // past every segment that ends short of the station
            while let Some(&l) = lengths.get(seg) {
                if walked + l < want && seg + 1 < lengths.len() {
                    walked += l;
                    seg += 1;
                } else {
                    break;
                }
            }
            let (Some(&a), Some(&b), Some(&l)) =
                (points.get(seg), points.get(seg + 1), lengths.get(seg))
            else {
                return Err(invalid("a chain of no length"));
            };
            let t = if l > 0.0 {
                ((want - walked) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            a + (b - a) * t
        };
        out.push(SectionFrame {
            p,
            leave,
            bend: Vec3::ZERO,
            bend_change: Vec3::ZERO,
        });
    }
    Ok(out)
}

const OP_TURNS: &str = "sweep::section_blend::open_section_turns";

/// Which open cross-sections of a blend to turn round, given each one's first and last point in
/// the blend's order (`ends`), so that each runs the way the one before it runs once that one is
/// turned: a blend joins its sections' stations in order, so a section drawn the other way round
/// would twist the blend through itself. The first stays; a later one is turned where its ends
/// lie further from the one before's as they are than crosswise (`|s - s'| + |e - e'|` greater
/// than `|s - e'| + |e - s'|`, `s'` and `e'` the one before's ends once turned); a tie keeps it.
///
/// # Errors
/// `InvalidInput` for a point not finite; `Unsupported` for a closed section, its ends within the
/// kernel's zone tolerance of each other (where two points are one): it has no ends to pair, and
/// its winding and seam would have to be matched, which a turn does not do.
pub fn open_section_turns(k: &crate::kernel::Kernel, ends: &[[Point3; 2]]) -> Result<Vec<bool>> {
    let invalid = |reason| SolidError::invalid_input(OP_TURNS, reason);
    let zone = crate::geom::tol::zone_tol_3d(k, crate::geom::tol::SmallTopoType::NormalSize);
    let mut out = Vec::new();
    let mut before: Option<[Point3; 2]> = None;
    for &[s, e] in ends {
        if !(finite(s) && finite(e)) {
            return Err(invalid("a section end that is not finite"));
        }
        if s.distance(e) <= zone {
            return Err(SolidError::Unsupported {
                operation: OP_TURNS,
                reason: "a closed section: its winding and seam are not matched by a turn",
            });
        }
        let turn = before.is_some_and(|[ps, pe]| {
            s.distance(ps) + e.distance(pe) > s.distance(pe) + e.distance(ps)
        });
        before = Some(if turn { [e, s] } else { [s, e] });
        out.push(turn);
    }
    Ok(out)
}

/// Face `f`'s direction out across edge `e` at the edge's parameter `t`: the binormal of `f`'s
/// first use of `e`, reversed.
fn outward(
    k: &crate::kernel::Kernel,
    b: &mut Brep,
    e: crate::topology::EdgeId,
    f: crate::topology::FaceId,
    t: f64,
) -> Result<Vec3> {
    use crate::topology::{edge, edgeuse};
    let mut found = None;
    for u in edge::edgeuses(b, e, None, None)? {
        if edgeuse::p1::face(b, u)? == Some(f) {
            found = Some(u);
            break;
        }
    }
    let u = found.ok_or_else(|| frames_invalid("a chain edge its support face does not use"))?;
    let into = edgeuse::evaluate_binormal(k, b, u, t, true, &edgeuse::BinormalOptions::default())?;
    Ok(-into.binormal)
}

/// A station of a chain ([`Walk::stations`]): the edge it is on, the edge's parameter there,
/// and its point.
struct Station {
    edge: crate::topology::EdgeId,
    t: f64,
    p: Point3,
    along_in_edge: Option<Vec3>,
}

/// One curve of a run of curves joined end to end: the curve, its interval, and whether the run
/// goes backwards along it.
#[derive(Clone, Debug)]
pub struct Leg {
    /// The curve.
    pub curve: crate::curve::curve::Curve,
    /// The part of it the run takes.
    pub ivl: crate::geom::extent1d::Extent1d,
    /// Whether the run goes from the interval's end to its start.
    pub backwards: bool,
}

/// A place on a run of curves ([`stop_at`]).
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    /// The leg it is on, by its place in the run.
    pub leg: usize,
    /// The leg's curve parameter there.
    pub t: f64,
    /// Its point.
    pub p: Point3,
    /// At an end of the leg's curve, the unit direction along the curve into its interval.
    pub along_in_edge: Option<Vec3>,
}

/// Edges in a row along a chain that one face bounds.
struct FaceRun {
    /// The share of the chain's length it starts at.
    from: f64,
    /// The faces bounding each of its edges.
    faces: Vec<crate::topology::FaceId>,
    /// Its first edge, as an index into [`Walk::legs`].
    first: usize,
}

/// An edge chain walked for its frames: what [`walk_chain`] returns, and what
/// [`Walk::station_points`] reads.
pub struct Walk {
    /// The chain's edges, in order.
    edges: Vec<crate::topology::EdgeId>,
    /// Each edge's curve, as the chain runs along it.
    legs: Vec<Leg>,
    /// The faces each edge bounds.
    edge_faces: Vec<Vec<crate::topology::FaceId>>,
    /// The faces bounding every edge of the chain.
    faces: Vec<crate::topology::FaceId>,
    /// The first edge and the parameter of its middle.
    first_middle: (crate::topology::EdgeId, f64),
    /// The first edge's middle point.
    middle: Point3,
}

/// The chain `chain` of `b`: each edge turned to run on from the one before (the first to run
/// into the second), the faces bounding all of them, and the first edge's middle.
///
/// # Errors
/// `InvalidInput` for a chain that is empty or does not join end to start, or an edge without
/// a curve; those of the topology and the evaluation.
pub fn walk_chain(
    k: &crate::kernel::Kernel,
    b: &Brep,
    chain: &[crate::topology::EdgeId],
) -> Result<Walk> {
    use crate::topology::{edge, edgeuse::p1 as eu};
    if chain.is_empty() {
        return Err(frames_invalid("an empty chain"));
    }
    // each edge's run: its curve, interval and whether it runs backwards in the chain
    let ends = |e| -> Result<(
        Option<crate::topology::VertexId>,
        Option<crate::topology::VertexId>,
    )> { Ok((edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)) };
    let faces_of = |e| -> Result<Vec<crate::topology::FaceId>> {
        let mut out = Vec::new();
        for u in edge::edgeuses(b, e, None, None)? {
            if let Some(f) = eu::face(b, u)? {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        Ok(out)
    };
    let mut legs = Vec::new();
    let mut edge_faces = Vec::new();
    let mut at: Option<crate::topology::VertexId> = None;
    for (i, &e) in chain.iter().enumerate() {
        let (s, t) = ends(e)?;
        let backwards = match (i, at) {
            // the first runs into the second
            (0, _) => match chain.get(1) {
                Some(&next) => {
                    let (ns, nt) = ends(next)?;
                    !(t.is_some() && (t == ns || t == nt))
                }
                None => false,
            },
            (_, Some(v)) if s == Some(v) => false,
            (_, Some(v)) if t == Some(v) => true,
            _ => {
                return Err(frames_invalid(
                    "a chain whose edges do not join end to start",
                ))
            }
        };
        at = if backwards { s } else { t };
        let curve = edge::evaluation_curve(b, e)?
            .ok_or_else(|| frames_invalid("a chain edge without a curve"))?;
        let ivl = edge::interval(b, e)?;
        legs.push(Leg {
            curve,
            ivl,
            backwards,
        });
        edge_faces.push(faces_of(e)?);
    }
    let (Some(first), Some(&first_edge)) = (legs.first(), chain.first()) else {
        return Err(frames_invalid("an empty chain"));
    };
    let middle_t = first.ivl.evaluate(0.5);
    let middle = first.curve.evaluate_point(k, middle_t)?;
    // the faces every chain edge bounds
    let mut faces = edge_faces.first().cloned().unwrap_or_default();
    for theirs in edge_faces.iter().skip(1) {
        faces.retain(|f| theirs.contains(f));
    }
    let first_middle = (first_edge, middle_t);
    Ok(Walk {
        edges: chain.to_vec(),
        legs,
        edge_faces,
        faces,
        first_middle,
        middle,
    })
}

/// The length of each leg of a run of curves, and of the whole run.
///
/// # Errors
/// `InvalidInput` for a leg whose length is not finite or a run of no length; those of the
/// lengths and evaluations.
pub fn leg_lengths(k: &crate::kernel::Kernel, legs: &[Leg]) -> Result<(Vec<f64>, f64)> {
    let mut lengths = Vec::new();
    for run in legs {
        let chord = run
            .curve
            .evaluate_point(k, run.ivl.min())?
            .distance(run.curve.evaluate_point(k, run.ivl.max())?);
        let len = run.curve.length(k, &run.ivl, 1e-9 * (1.0 + chord))?;
        if !(len.is_finite() && len >= 0.0) {
            return Err(frames_invalid("a chain edge whose length is not finite"));
        }
        lengths.push(len);
    }
    let total: f64 = lengths.iter().sum();
    if !(total.is_finite() && total > 0.0) {
        return Err(frames_invalid("a chain of no length"));
    }
    Ok((lengths, total))
}

/// The place at the arc length `s` along a run of curves whose legs have `lengths`
/// ([`leg_lengths`]). One nearer than `snap` to an end of its leg is that end, exactly.
///
/// # Errors
/// `InvalidInput` for a run without legs; those of the arc lengths and evaluations.
pub fn stop_at(
    k: &crate::kernel::Kernel,
    legs: &[Leg],
    lengths: &[f64],
    s: f64,
    snap: f64,
) -> Result<Stop> {
    // the leg the station is on, and how far along it
    let mut left = s;
    let mut pick = 0;
    for (j, &l) in lengths.iter().enumerate() {
        pick = j;
        if left <= l || j + 1 == lengths.len() {
            break;
        }
        left -= l;
    }
    let (run, &len) = (
        legs.get(pick)
            .ok_or_else(|| frames_invalid("a chain's run"))?,
        lengths
            .get(pick)
            .ok_or_else(|| frames_invalid("a chain's run"))?,
    );
    let (curve, ivl) = (&run.curve, &run.ivl);
    // `clamp(0.0, len)` without its panic
    let left = if left < 0.0 {
        0.0
    } else if left > len {
        len
    } else {
        left
    };
    let (start, end) = if run.backwards {
        (ivl.max(), ivl.min())
    } else {
        (ivl.min(), ivl.max())
    };
    let t = if left >= len || len - left < snap {
        end
    } else if left < snap {
        start
    } else {
        let along = if run.backwards { -left } else { left };
        curve
            .find_parameter_at_arc_length(k, start, along)?
            .end_param
    };
    // `clamp(ivl.min(), ivl.max())` without its panic on a reversed or NaN interval
    let t = if t < ivl.min() {
        ivl.min()
    } else if t > ivl.max() {
        ivl.max()
    } else {
        t
    };
    let span = (ivl.max() - ivl.min()).abs();
    let end_tol = 1e-12 * span.max(1.0);
    let along_in_edge = if t <= ivl.min() + end_tol {
        curve
            .evaluate(k, ivl.min(), 1, true, true)
            .ok()
            .and_then(|d| d.get(1).copied())
            .and_then(|v| v.unitize().ok())
    } else if t >= ivl.max() - end_tol {
        curve
            .evaluate(k, ivl.max(), 1, false, true)
            .ok()
            .and_then(|d| d.get(1).copied())
            .and_then(|v| (-v).unitize().ok())
    } else {
        None
    };
    Ok(Stop {
        leg: pick,
        t,
        p: curve.evaluate_point(k, t)?,
        along_in_edge,
    })
}

impl Walk {
    /// Each edge's curve, as the chain runs along it.
    #[must_use]
    pub fn legs(&self) -> &[Leg] {
        &self.legs
    }

    /// The chain in the fewest runs of edges that one face bounds, each taking as many edges as
    /// share a face, from the chain's start on. `lengths` are the chain's ([`leg_lengths`]).
    fn face_runs(&self, (lengths, total): &(Vec<f64>, f64)) -> Vec<FaceRun> {
        let mut out: Vec<FaceRun> = Vec::new();
        let mut before = 0.0;
        for (first, (faces, len)) in self.edge_faces.iter().zip(lengths).enumerate() {
            // an edge of no length parts nothing
            if *len > 0.0 {
                let shared: Vec<_> = out.last().map_or_else(Vec::new, |r| {
                    let both = r.faces.iter().filter(|f| faces.contains(f));
                    both.copied().collect()
                });
                match out.last_mut() {
                    Some(r) if !shared.is_empty() => r.faces = shared,
                    _ => out.push(FaceRun {
                        from: before / total,
                        faces: faces.clone(),
                        first,
                    }),
                }
            }
            before += len;
        }
        out
    }

    /// The faces bounding the run of `runs` that a part of the chain lies in, and the middle
    /// point of that run's first edge. No faces for a part that passes from one run to the next.
    ///
    /// # Errors
    /// Those of the evaluation.
    fn support_of(
        &self,
        k: &crate::kernel::Kernel,
        runs: &[FaceRun],
        [from, to]: [f64; 2],
    ) -> Result<(Vec<crate::topology::FaceId>, Point3)> {
        let middle = f64::midpoint(from, to);
        let next = runs.partition_point(|r| r.from <= middle);
        let run = next.checked_sub(1).and_then(|at| runs.get(at));
        let run = run.ok_or_else(|| frames_invalid("a chain of no length"))?;
        let end = runs.get(next).map_or(1.0, |r| r.from);
        let within = from >= run.from - SHARE_ROUNDING && to <= end + SHARE_ROUNDING;
        let first = self.legs.get(run.first);
        let first = first.ok_or_else(|| frames_invalid("a chain's run"))?;
        let middle = first.curve.evaluate_point(k, first.ivl.evaluate(0.5))?;
        let faces = if within {
            run.faces.clone()
        } else {
            Vec::new()
        };
        Ok((faces, middle))
    }

    /// `count` stations at even arc length along the part `between` two shares of the chain's
    /// length, its ends included. `lengths` are the chain's ([`leg_lengths`]).
    ///
    /// # Errors
    /// Those of the evaluations.
    fn stations(
        &self,
        k: &crate::kernel::Kernel,
        (lengths, total): &(Vec<f64>, f64),
        count: usize,
        between: [f64; 2],
    ) -> Result<Vec<Station>> {
        let mut out = Vec::new();
        for i in 0..count {
            let s = station_length(*total, between, i, count - 1);
            let at = stop_at(k, &self.legs, lengths, s, 0.0)?;
            out.push(Station {
                edge: *self
                    .edges
                    .get(at.leg)
                    .ok_or_else(|| frames_invalid("a chain's run"))?,
                t: at.t,
                p: at.p,
                along_in_edge: at.along_in_edge,
            });
        }
        Ok(out)
    }

    /// The points of `count` stations at even arc length along each of the `parts` of the chain,
    /// its ends included: the stations [`section_frames_in_parts`] reads its frames at.
    ///
    /// # Errors
    /// `InvalidInput` for a count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`] or a part not in
    /// the chain; those of the lengths and evaluations.
    pub fn station_points(
        &self,
        k: &crate::kernel::Kernel,
        count: usize,
        parts: &[[f64; 2]],
    ) -> Result<Vec<Vec<Point3>>> {
        if !(MIN_STATIONS..=MAX_STATIONS).contains(&count) {
            return Err(frames_invalid("a section's frames take 2 to 257 stations"));
        }
        let lengths = leg_lengths(k, &self.legs)?;
        let mut out = Vec::new();
        for &part in parts {
            check_part(part)?;
            let stations = self.stations(k, &lengths, count, part)?;
            out.push(stations.into_iter().map(|s| s.p).collect());
        }
        Ok(out)
    }
}

/// The share of a unit direction across a knot line up to which it runs along that line, when the
/// two spans beside the line each point to the other. The direction, and with it the frame, is the
/// same on both to within this share, so it bounds what taking either one changes; it is no
/// estimate of the rounding. The rounding itself is a few units in the last place of the surface's
/// largest coordinate over its size, so it stays below this for a wall up to a million times its
/// own radius from the origin (walls of radius 5 to 40 mm: none refused 7.6 km out, some 76 km out).
const ALONG_KNOT: f64 = 1e-9;

#[derive(Clone, Copy, PartialEq)]
enum SpanSide {
    /// Evaluate derivatives on the span `leave` enters (`section_frames`).
    Outgoing,
    /// Evaluate derivatives on the support face's material span (`section_frames_outward`):
    /// opposite `leave` along the inward binormal, and at a chain-edge endpoint guided
    /// lexicographically by `along_in_edge` first so a sheared corner does not cross
    /// the adjacent trim boundary into a discarded span.
    Material { along_in_edge: Option<Vec3> },
}

/// The frame at the place `at` of an edge of a face with the surface `surf`, leaving the face
/// outward along `leave`'s part in the tangent plane, with the shape of the face's own side of
/// the edge.
///
/// # Errors
/// `InvalidInput` for a `leave` square to the face or a surface singular there; those of the
/// projection and the evaluations.
pub fn stop_frame(
    k: &crate::kernel::Kernel,
    surf: &Surface,
    at: &Stop,
    leave: Vec3,
) -> Result<SectionFrame> {
    let along_in_edge = at.along_in_edge;
    frame_at(k, surf, at.p, leave, SpanSide::Material { along_in_edge })
}

/// The span beside a knot line that [`frame_at`] has left for the other one: the share of the
/// direction that ran across the line there, and the side of the other parameter it was read on.
#[derive(Clone, Copy, Default)]
struct LeftSpan(Option<(f64, crate::nurbs::knots::Side)>);

impl LeftSpan {
    /// The side to go on with from `now`, whose span points to the side `to` with the share
    /// `across` of the direction. It is `to`, but for a span left before: the two spans point to
    /// each other then, which at a smooth knot is only rounding in their own derivatives, and
    /// `now` stays where both shares are within [`ALONG_KNOT`]. At a crease one of them is not.
    /// Where knot lines of both parameters meet, the two are compared on one side `other` of the
    /// other parameter: only one of the two shares of a direction can be rounding, so that side
    /// settles first.
    fn next(
        &mut self,
        now: crate::nurbs::knots::Side,
        to: crate::nurbs::knots::Side,
        across: f64,
        other: crate::nurbs::knots::Side,
    ) -> crate::nurbs::knots::Side {
        if to == now {
            return now;
        }
        match self.0.replace((across, other)) {
            Some((before, on)) if on == other && before.max(across) <= ALONG_KNOT => now,
            _ => to,
        }
    }
}

/// The frame at `p` on `surf` leaving along `leave`'s part in the tangent plane
/// ([`section_frames`]).
fn frame_at(
    k: &crate::kernel::Kernel,
    surf: &Surface,
    p: Point3,
    leave: Vec3,
    span_side: SpanSide,
) -> Result<SectionFrame> {
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::nurbs::knots::Side;
    let foot = crate::query::api_queries::surface_closest_point(k, surf, p)?;
    let uv = *foot
        .uvs
        .first()
        .ok_or_else(|| frames_invalid("a station with no foot on the support face"))?;
    // A geometrically smooth knot may change parameter speed. Choose the outgoing span
    // with its own Jacobian, then use that same span for all three derivatives.
    let mut sides = (Side::Left, Side::Left);
    let mut left = [LeftSpan::default(); 2];
    for _ in 0..4 {
        let d = surf.evaluate(
            k,
            uv,
            3,
            3,
            EvaluateFlags {
                u_side: sides.0,
                v_side: sides.1,
                non_zero_tangents: false,
                ..EvaluateFlags::default()
            },
        )?;
        let at = |i: usize, j: usize| -> Result<Vec3> {
            d.get(i)
                .and_then(|r| r.get(j))
                .copied()
                .ok_or_else(|| frames_invalid("a surface's derivatives"))
        };
        let (su, sv) = (at(1, 0)?, at(0, 1)?);
        let n = su
            .cross(sv)
            .unitize()
            .map_err(|_| frames_invalid("a support surface singular at a station"))?;
        let w = (leave - n * leave.dot(n)).unitize().map_err(|_| {
            frames_invalid("a leave direction normal to the support face at a station")
        })?;
        // S_u du + S_v dv = w, by its normal equations
        let (a, bb, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = a * c - bb * bb;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(det > 0.0) {
            return Err(frames_invalid("a support surface singular at a station"));
        }
        let du = (c * w.dot(su) - bb * w.dot(sv)) / det;
        let dv = (a * w.dot(sv) - bb * w.dot(su)) / det;
        let side = |d: f64, current| {
            if d < 0.0 {
                Side::Right
            } else if d > 0.0 {
                Side::Left
            } else {
                current
            }
        };
        let target = match span_side {
            SpanSide::Outgoing => (
                left[0].next(sides.0, side(du, sides.0), du.abs() * su.length(), sides.1),
                left[1].next(sides.1, side(dv, sides.1), dv.abs() * sv.length(), sides.0),
            ),
            SpanSide::Material { along_in_edge } => {
                let (du_in, dv_in) = (-du, -dv);
                if let Some(along) = along_in_edge {
                    let t_proj = along - n * along.dot(n);
                    let du_a = (c * t_proj.dot(su) - bb * t_proj.dot(sv)) / det;
                    let dv_a = (a * t_proj.dot(sv) - bb * t_proj.dot(su)) / det;
                    let scale = det::hypot(du_a, dv_a);
                    let pick = |d_a: f64, d_in: f64, cur| {
                        let d = if scale > 1e-12 && d_a.abs() > 1e-9 * scale {
                            d_a
                        } else {
                            d_in
                        };
                        side(d, cur)
                    };
                    (pick(du_a, du_in, sides.0), pick(dv_a, dv_in, sides.1))
                } else {
                    (side(du_in, sides.0), side(dv_in, sides.1))
                }
            }
        };
        if target != sides {
            sides = target;
            continue;
        }
        let c1 = at(1, 0)? * du + at(0, 1)? * dv;
        let c2 = at(2, 0)? * (du * du) + at(1, 1)? * (2.0 * du * dv) + at(0, 2)? * (dv * dv);
        let c3 = at(3, 0)? * (du * du * du)
            + at(2, 1)? * (3.0 * du * du * dv)
            + at(1, 2)? * (3.0 * du * dv * dv)
            + at(0, 3)? * (dv * dv * dv);
        let (bend, bend_change) = shape(c1, c2, c3)?;
        if !(finite(bend) && finite(bend_change)) {
            return Err(frames_invalid("a station's shape is not finite"));
        }
        return Ok(SectionFrame {
            p,
            leave: w,
            bend,
            bend_change,
        });
    }
    let msg = match span_side {
        SpanSide::Outgoing => "no consistent outgoing span for the support frame",
        SpanSide::Material { .. } => "no consistent material span for the support frame",
    };
    Err(frames_invalid(msg))
}

/// The curvature vector of a curve with derivatives `c1`, `c2`, `c3`, and its arc-length
/// derivative: with `sigma = |c1|` and `t = c1 / sigma`, `kappa = (c2 - t (t . c2)) / sigma^2`,
/// and `d kappa / ds = (d kappa / d tau) / sigma`, differentiating each factor (`sigma' = t . c2`,
/// `t' = (c2 - t (t . c2)) / sigma`).
fn shape(c1: Vec3, c2: Vec3, c3: Vec3) -> Result<(Vec3, Vec3)> {
    let sigma = c1.length();
    // the floor on the tangent's length, divided by below: refused, never adjusted
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(sigma.is_finite() && sigma > 0.0) {
        return Err(frames_invalid(
            "a parameter line that does not move at a station",
        ));
    }
    let t = c1 * (1.0 / sigma);
    let a2 = t.dot(c2);
    let across = c2 - t * a2;
    let kappa = across * (1.0 / (sigma * sigma));
    let dt = across * (1.0 / sigma);
    let da2 = dt.dot(c2) + t.dot(c3);
    let dsigma = a2;
    let dacross = c3 - dt * a2 - t * da2;
    let dkappa =
        dacross * (1.0 / (sigma * sigma)) - across * (2.0 * dsigma / (sigma * sigma * sigma));
    Ok((kappa, dkappa * (1.0 / sigma)))
}
