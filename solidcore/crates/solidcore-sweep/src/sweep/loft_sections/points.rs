//! Points of loft sections: a point in space as a point of a section, a curve drawn as pieces of
//! equal share read at a fraction and back, and the points the loft's skin pairs with a point.
//!
//! Upstream: none (not in SMLib). SolidCraft's loft handle geometry (`crates/kernel`), moved into
//! the kernel so no application evaluates sections itself.
//!
//! | Rust                      | Upstream |
//! |---------------------------|----------|
//! | [`section_point_nearest`] | (none)   |
//! | [`section_point_within`]  | (none)   |
//! | [`section_vertex_within`] | (none)   |
//! | [`profile_point`]         | (none)   |
//! | [`profile_fraction`]      | (none)   |
//! | [`paired_points`]         | (none)   |
//!
//! Deviations: none (new code). Each search is of a fixed number of samples and refinement steps
//! per piece or knot span.

use super::{
    dist, length, length_to, match_loft_section_runs, nearest_closely,
    open::match_open_loft_sections, runs, section_ends_meet, LoftSection, MatchedSection,
    SectionPoint, MIN_EDGE, OP,
};
use crate::error::{Result, SolidError};
use crate::math::{Point2, Vec2, Vec3};
use crate::nurbs::crv_basic::Curve as NCurve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::prism::profile::Seg2;

fn not_finite() -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason: "a point or fraction that is not a finite number",
    }
}

fn finite2(p: Point2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// The point of `section` as given nearest the point `point` in space: the piece, the fraction
/// of that piece's own parameter, and the distance in space (off the plane included). `None`
/// for a section with no pieces.
///
/// # Errors
/// `InvalidInput` for a point that is not finite.
pub fn section_point_nearest(
    section: &LoftSection,
    point: Vec3,
) -> Result<Option<(SectionPoint, f64)>> {
    if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
        return Err(not_finite());
    }
    let d = point - section.origin;
    let normal = section.x.cross(section.y);
    let height = normal.unitize().map_or(0.0, |n| d.dot(n));
    let local = Vec2::new(d.dot(section.x), d.dot(section.y));
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, s) in section.segs.iter().enumerate() {
        let (t, gap) = nearest_closely(s, local);
        if best.is_none_or(|b| gap < b.2) {
            best = Some((i, t, gap));
        }
    }
    Ok(best.map(|(piece, fraction, gap)| {
        (
            SectionPoint { piece, fraction },
            (gap * gap + height * height).sqrt(),
        )
    }))
}

/// [`section_point_nearest`] for a point known no closer than `reach`, as where a guide rail
/// followed along a polyline crosses a section: the end of its piece where the point found lies
/// within `reach` of it along the piece (the nearer of the two), so a rail drawn through a
/// section's vertex meets the section at that vertex, not a few micrometres beside it (#17241).
/// The distance is that of the point found. Pinned by
/// `a_point_within_the_reach_of_a_vertex_is_that_vertex`.
///
/// # Errors
/// `InvalidInput` for a point that is not finite or a `reach` that is not a number.
pub fn section_point_within(
    section: &LoftSection,
    point: Vec3,
    reach: f64,
) -> Result<Option<(SectionPoint, f64)>> {
    if reach.is_nan() {
        return Err(not_finite());
    }
    let Some((found, gap)) = section_point_nearest(section, point)? else {
        return Ok(None);
    };
    let fraction = section.segs.get(found.piece).map_or(found.fraction, |s| {
        end_within(s, found.fraction, reach).unwrap_or(found.fraction)
    });
    Ok(Some((
        SectionPoint {
            piece: found.piece,
            fraction,
        },
        gap,
    )))
}

/// The vertex of the closed `section` that its point `at` is at, or within `reach` of along the
/// piece it is on: the end of one piece is the start of the next, and of the last piece vertex 0.
/// `None` for a point farther off, and for one of a piece the section has not got. What a loft's
/// connector and a guide rail beside it are compared by. Pinned by
/// `a_section_points_vertex_is_the_same_from_both_its_pieces`.
///
/// # Errors
/// `InvalidInput` for a fraction or a `reach` that is not a number.
pub fn section_vertex_within(
    section: &LoftSection,
    at: SectionPoint,
    reach: f64,
) -> Result<Option<usize>> {
    if reach.is_nan() || at.fraction.is_nan() {
        return Err(not_finite());
    }
    let Some(s) = section.segs.get(at.piece) else {
        return Ok(None);
    };
    let next = if at.piece + 1 == section.segs.len() {
        0
    } else {
        at.piece + 1
    };
    Ok(end_within(s, at.fraction, reach).map(|end| if end > 0.0 { next } else { at.piece }))
}

/// The end of the piece `s`, 0 or 1, that its point at `fraction` lies within `reach` of along it:
/// the nearer of the two.
///
/// The lengths along the piece are sums over a few samples, which a conic of a large weight, bent
/// all but wholly at its two ends, can throw far off. No length is less than the straight way, so
/// that has to be within `reach` as well (#36832 review). Pinned by
/// `a_point_far_from_a_vertex_stays_where_the_lengths_along_its_piece_are_wrong`.
fn end_within(s: &Seg2, fraction: f64, reach: f64) -> Option<f64> {
    // At an end already, where the lengths may differ in their last digits.
    if fraction <= 0.0 {
        return Some(0.0);
    }
    if fraction >= 1.0 {
        return Some(1.0);
    }
    let (along, at) = (length_to(s, fraction), s.point_at(fraction));
    let straight = |end: f64| dist(s.point_at(end), at);
    let (before, after) = (
        along.max(straight(0.0)),
        (length(s) - along).max(straight(1.0)),
    );
    if before.min(after) > reach {
        None
    } else if before <= after {
        Some(0.0)
    } else {
        Some(1.0)
    }
}

/// The piece and its own parameter of `fraction` of a curve drawn as `n` pieces of equal share:
/// piece `floor(fraction n)`, the rest of `fraction n` its parameter (the last piece takes 1).
pub(in crate::sweep::loft_sections) fn share(n: usize, fraction: f64) -> (usize, f64) {
    let nf = n as f64;
    // (max and min, not clamp: they never panic, and a fraction that is not a number lands
    // at 0, which its callers refused before)
    let at = (fraction * nf).max(0.0).min(nf);
    // (a whole number below n: the cast is of a small number)
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let piece = (at.floor() as usize).min(n.saturating_sub(1));
    (piece, (at - piece as f64).clamp(0.0, 1.0))
}

/// The point at `fraction` (0 to 1) of a curve drawn as `pieces` of equal share: each piece
/// takes the same part of the fraction, at its own parameter.
///
/// # Errors
/// `InvalidInput` for no pieces or a fraction that is not a finite number in [0, 1].
pub fn profile_point(pieces: &[Seg2], fraction: f64) -> Result<Point2> {
    if !(0.0..=1.0).contains(&fraction) {
        return Err(not_finite());
    }
    let (piece, t) = share(pieces.len(), fraction);
    let s = pieces.get(piece).ok_or(SolidError::InvalidInput {
        operation: OP,
        reason: "a curve with no pieces",
    })?;
    let p = s.point_at(t);
    if finite2(p) {
        Ok(p)
    } else {
        Err(not_finite())
    }
}

/// The fraction (0 to 1) of a curve drawn as `pieces` of equal share nearest the point `point`,
/// and its distance: searched on every piece, or on piece `hint` alone where it is one of them.
/// `None` for no pieces.
///
/// # Errors
/// `InvalidInput` for a point that is not finite.
pub fn profile_fraction(
    pieces: &[Seg2],
    point: Point2,
    hint: Option<usize>,
) -> Result<Option<(f64, f64)>> {
    if !finite2(point) {
        return Err(not_finite());
    }
    let n = pieces.len() as f64;
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, s) in pieces.iter().enumerate() {
        if hint.is_some_and(|h| h != i && h < pieces.len()) {
            continue;
        }
        let (t, gap) = nearest_closely(s, point);
        if best.is_none_or(|b| gap < b.2) {
            best = Some((i, t, gap));
        }
    }
    Ok(best.map(|(i, t, gap)| ((i as f64 + t) / n, gap)))
}

/// A matched piece as the curve its runs are made from: its homogeneous Bézier spans placed in
/// space on its plane, end to end on a knot vector of full multiplicity over [0, 1].
fn section_curve(s: &LoftSection, seg: &Seg2) -> Option<runs::SectionCurve> {
    let spans: Vec<Vec<[f64; 4]>> = seg
        .spans()?
        .iter()
        .map(|sp| {
            sp.iter()
                .map(|h| {
                    let at = s.origin * h[2] + s.x * h[0] + s.y * h[1];
                    [at.x, at.y, at.z, h[2]]
                })
                .collect()
        })
        .collect();
    spans_curve(&spans)
}

/// Bézier spans of one degree, end to end (homogeneous control points), as one curve on [0, 1]
/// with an equal share of it each. `None` for no spans, spans of degree 0 or of several degrees.
pub(super) fn spans_curve(spans: &[Vec<[f64; 4]>]) -> Option<runs::SectionCurve> {
    let degree = spans.iter().map(|sp| sp.len().saturating_sub(1)).max()?;
    if degree == 0 || spans.iter().any(|sp| sp.len() != degree + 1) {
        return None;
    }
    let count = spans.len();
    let mut knots = vec![0.0; degree + 1];
    let mut points: Vec<[f64; 4]> = Vec::new();
    for (i, sp) in spans.iter().enumerate() {
        points.extend(sp.iter().skip(usize::from(i > 0)));
        if i + 1 < count {
            let k = (i + 1) as f64 / count as f64;
            knots.extend(std::iter::repeat_n(k, degree));
        }
    }
    knots.extend(std::iter::repeat_n(1.0, degree + 1));
    Some(runs::SectionCurve {
        degree,
        knots,
        points,
    })
}

/// A run's curve as the kernel's NURBS curve.
pub(super) fn run_curve(c: &runs::SectionCurve) -> Option<NCurve> {
    let cpts = c
        .points
        .iter()
        .map(|h| CPoint::new(h[0], h[1], h[2], h[3]))
        .collect();
    NCurve::new(cpts, c.degree, c.knots.clone()).ok()
}

/// The point of `c` at `t`, read from the span on its right (from the left at its end).
pub(super) fn eval_at(c: &NCurve, t: f64) -> Option<Vec3> {
    let last = c.knots().last().copied()?;
    let side = if t >= last { Side::Right } else { Side::Left };
    c.eval(t, side).ok()
}

/// The parameter of the point of `c` nearest `p` and its distance: the nearest of nine points
/// on each knot span, refined by a golden-section search between the points either side of it
/// (which may be on spans of very different widths).
pub(super) fn nearest_on_curve(c: &NCurve, p: Vec3) -> Option<(f64, f64)> {
    let gap = |t: f64| eval_at(c, t).map_or(f64::INFINITY, |q| (q - p).length());
    let mut breaks: Vec<f64> = c.knots().to_vec();
    breaks.dedup();
    let mut samples = vec![*breaks.first()?];
    for pair in breaks.windows(2) {
        let &[a, b] = pair else { continue };
        if b > a {
            let step = (b - a) / 8.0;
            samples.extend((1..8).map(|i| a + step * f64::from(i)));
            samples.push(b);
        }
    }
    let mut best: Option<(usize, f64)> = None;
    for (i, t) in samples.iter().enumerate() {
        let d = gap(*t);
        if best.is_none_or(|b| d < b.1) {
            best = Some((i, d));
        }
    }
    let (i, _) = best?;
    let at = |i: usize| samples.get(i.min(samples.len().saturating_sub(1))).copied();
    let (mut lo, mut hi) = (at(i.saturating_sub(1))?, at(i + 1)?);
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if gap(x) < gap(y) {
            hi = y;
        } else {
            lo = x;
        }
    }
    let t = 0.5 * (lo + hi);
    let d = gap(t);
    d.is_finite().then_some((t, d))
}

/// The place `found` (parameter and gap) of `p` on a curve whose points are `point_at` over
/// [`from`, `to`], or the other place where the curve passes `p` as near, within `within` of it,
/// going more nearly along `along`: a curve that crosses itself is at one point twice, and only
/// its direction there tells which pass is meant (either way round, as a section can be turned).
/// `found` where no other place goes clearly nearer that way.
pub(super) fn same_pass(
    found: (f64, f64),
    (from, to): (f64, f64),
    spans: usize,
    p: Vec3,
    along: Option<Vec3>,
    within: f64,
    point_at: impl Fn(f64) -> Option<Vec3>,
) -> (f64, f64) {
    /// How much nearer to `along` (the cosine between them) another place must go.
    const CLEARLY: f64 = 1e-6;
    let Some(along) = along.and_then(|a| a.unitize().ok()) else {
        return found;
    };
    let gap = |t: f64| point_at(t).map_or(f64::INFINITY, |q| (q - p).length());
    // The share of the direction at `t`, by the points a little either side, along `along`.
    let share = |t: f64| {
        let h = (to - from) * 1e-6;
        let (a, b) = (point_at((t - h).max(from)), point_at((t + h).min(to)));
        a.zip(b)
            .and_then(|(a, b)| (b - a).unitize().ok())
            .map_or(0.0, |d| d.dot(along).abs())
    };
    let count = 32 * spans.max(1);
    let step = (to - from) / count as f64;
    let at = |i: usize| (from + step * i as f64).min(to);
    let gaps: Vec<f64> = (0..=count).map(|i| gap(at(i))).collect();
    let mut best = (found, share(found.0));
    for (i, d) in gaps.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|j| gaps.get(j));
        let after = gaps.get(i + 1);
        if before.is_some_and(|b| b < d) || after.is_some_and(|a| a < d) {
            continue;
        }
        let (mut lo, mut hi) = (at(i.saturating_sub(1)), at(i + 1));
        let g = 0.5 * (5f64.sqrt() - 1.0);
        for _ in 0..80 {
            let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
            if gap(x) < gap(y) {
                hi = y;
            } else {
                lo = x;
            }
        }
        let t = 0.5 * (lo + hi);
        let (d, s) = (gap(t), share(t));
        if d <= found.1.max(within) && s > best.1 + CLEARLY {
            best = ((t, d), s);
        }
    }
    best.0
}

/// The points the loft's skin pairs with `point` on section `section`: one on every section as
/// given, in loft order (`point` itself on its own section). The sections are matched as the
/// loft matches them (closed ones by [`match_loft_section_runs`] with `connectors` and `guides`,
/// open ones by [`match_open_loft_sections`] with `connectors`), their matched pieces made into
/// runs as the skin takes them ([`runs::loft_runs`], tangent joints matched), and the point is
/// found on its section's run curves; each other section's point is its run curve of the same
/// column at the same parameter, read back onto the section as given.
///
/// `None` where the pairing cannot be read: a section index or point not on the sections, the
/// point farther than the zone tolerance from its section's run curves, the runs refused (open
/// sections whose runs cannot be brought to one count), or a run curve that is not a curve.
/// `by_rounding` as [`runs::loft_runs`], for open sections: closed ones are always taken so.
///
/// # Errors
/// Those of the matching (the connectors' typed refusals among them).
#[allow(clippy::too_many_arguments)] // one flag more than the match takes
pub fn paired_points(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    guides: &[Vec<SectionPoint>],
    section: usize,
    point: SectionPoint,
    max_segments: usize,
    by_rounding: bool,
) -> Result<Option<Vec<SectionPoint>>> {
    let Some(own) = sections.get(section) else {
        return Ok(None);
    };
    let Some(given) = own.segs.get(point.piece) else {
        return Ok(None);
    };
    if !(0.0..=1.0).contains(&point.fraction) {
        return Err(not_finite());
    }
    let closed = sections.iter().all(|s| {
        s.segs
            .first()
            .zip(s.segs.last())
            .is_some_and(|(a, b)| section_ends_meet(a, b, MIN_EDGE))
    });
    let matched = if closed {
        match_loft_section_runs(sections, joins, connectors, guides, max_segments)?
    } else {
        match_open_loft_sections(sections, joins, connectors, max_segments, by_rounding)?
    };
    let run_sections: Option<Vec<runs::RunSection>> = sections
        .iter()
        .zip(&matched.sections)
        .map(|(s, m): (&LoftSection, &MatchedSection)| {
            let pieces = m
                .segs
                .iter()
                .map(|g| section_curve(s, g))
                .collect::<Option<Vec<_>>>()?;
            Some(runs::RunSection {
                pieces,
                joins: m.joins.clone(),
            })
        })
        .collect();
    let Some(run_sections) = run_sections else {
        return Ok(None);
    };
    let Ok(columns) = runs::loft_runs(&run_sections, closed, true, closed || by_rounding) else {
        return Ok(None);
    };
    // The point in space, and where it lies on its section's runs.
    let p2 = given.point_at(point.fraction);
    let at = own.origin + own.x * p2.x + own.y * p2.y;
    let mut best: Option<(usize, f64, f64)> = None;
    for (r, run) in columns.get(section).into_iter().flatten().enumerate() {
        let Some(c) = run_curve(&run.curve) else {
            return Ok(None);
        };
        if let Some((t, d)) = nearest_on_curve(&c, at) {
            if best.is_none_or(|b| d < b.2) {
                best = Some((r, t, d));
            }
        }
    }
    let Some((r, t, d)) = best else {
        return Ok(None);
    };
    let size = at.length().max(1.0);
    if !(d <= MIN_EDGE * size) {
        return Ok(None);
    }
    let mut out = Vec::new();
    for (k, (s, runs)) in sections.iter().zip(&columns).enumerate() {
        if k == section {
            out.push(point);
            continue;
        }
        let Some(c) = runs.get(r).and_then(|run| run_curve(&run.curve)) else {
            return Ok(None);
        };
        let Some(q) = eval_at(&c, t) else {
            return Ok(None);
        };
        match section_point_nearest(s, q)? {
            Some((p, _)) => out.push(p),
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of 20 along x whose knots leave a very short span at its middle, as a tangent joint
    /// can: the point at 10.4 is on the wide span after it, though the sample nearest it is the
    /// short span's end. It is found there, at its share of that span.
    #[test]
    fn the_nearest_point_beside_a_very_short_span_is_found_on_the_wide_one() {
        let run = runs::SectionCurve {
            degree: 1,
            knots: vec![0.0, 0.0, 0.5, 0.500_001, 1.0, 1.0],
            points: [0.0, 10.0, 10.00001, 20.0]
                .iter()
                .map(|x| [*x, 0.0, 0.0, 1.0])
                .collect(),
        };
        let c = run_curve(&run).unwrap();
        for (x, t) in [
            (10.4, 0.500_001 + 0.499_999 * (0.39999 / 9.99999)),
            (9.6, 0.48),
        ] {
            let (at, gap) = nearest_on_curve(&c, Vec3::new(x, 0.0, 0.0)).unwrap();
            assert!(
                gap < 1e-9 && (at - t).abs() < 1e-9,
                "{at} for {t}, {gap} off"
            );
        }
    }
}
