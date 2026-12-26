//! Open loft sections in space matched as planar ones are ([`super::match_open_loft_sections`]):
//! a section drawn as 3D curves, or picked from a body's edges, whose pieces are spans in space
//! ([`PathSpan`]) on no one plane. The match is the planar one, operation for operation: each
//! section turned to run the way the one before it does, cut at the connectors, and given the
//! same number of runs in every strip between them. Only the pieces differ: here they are cut,
//! halved, measured and turned in space.
//!
//! Upstream: none (not in SMLib). New: the planar open match ([`super`]) given 3D pieces.
//!
//! | Rust                                    | Upstream |
//! |-----------------------------------------|----------|
//! | [`match_open_space_loft_sections`]      | (none)   |
//! | [`space_section_point_nearest`]         | (none)   |
//! | [`space_paired_points`]                 | (none)   |
//!
//! **A piece's parameter.** A [`SectionPoint`]'s fraction is of the piece's own parameter: a
//! line's and an arc's in proportion to length (an arc's to its angle), a rational Bézier
//! span's its Bézier parameter. A sketch curve on its plane ([`PathSpan::Curve`]) is taken as
//! the same curve in space on the same parameter: a sketch line or arc as a line or an arc, a
//! cubic, Bézier or conic as its rational Bézier span ([`PathSpan::space_bezier`]); the matched
//! pieces are given so.
//!
//! **Cuts.** A piece is cut where a connector lands (or halved) at its parameter: a line's point
//! moved along it, an arc's turned by that share of its angle, a Bézier span's by de Casteljau
//! on its homogeneous control points (NURBS Book §1.4), so each piece is exactly part of the
//! curve it was cut from and its parameter is that curve's moved linearly.
//!
//! Deviations: none (new code). Work is bounded by the pieces and `max_segments`, as the planar
//! match's is.

use cad_geom::bezier::{split, HPoint, SpaceBezier};
use cad_geom::path::PathSpan;
use cad_geom::space_section::span_beziers;
use cad_values::Seg2 as SketchSeg;

use super::super::points::{eval_at, nearest_on_curve, passes, run_curve, spans_curve};
use super::super::{runs, SectionPoint, ShownConnector, MIN_EDGE, OP};
use super::{matched_open, Matched, OpenSection, OpenSeg};
use crate::error::{Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve as NCurve;

/// An open loft section in space: its pieces, end to end.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceSection {
    /// The pieces, end to end.
    pub spans: Vec<PathSpan>,
}

/// A 3D section as the walls are built through it ([`match_open_space_loft_sections`]): its
/// pieces, the given pieces each is part of, and whether each goes on the run of one curve of
/// the piece before it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceMatchedSection {
    /// The pieces, in space, each exactly part of the given piece it comes from.
    pub spans: Vec<PathSpan>,
    /// For each piece, the given piece it is part of (one).
    pub from: Vec<Vec<usize>>,
    /// For each piece, whether it goes on the run of one curve of the piece before it; never
    /// at 0.
    pub joins: Vec<bool>,
}

/// 3D sections as [`match_open_space_loft_sections`] matches them, and the connectors it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceLoftMatch {
    /// The matched sections, in loft order.
    pub sections: Vec<SpaceMatchedSection>,
    /// The connectors, in the order of their vertices (as the planar match shows them).
    pub shown: Vec<ShownConnector>,
}

fn v3(p: cad_values::Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// `span` as the match holds it: a sketch line or arc as a line or an arc in space, any other
/// sketch curve as its rational Bézier span on the same parameter. `None` for a sketch curve that
/// does not evaluate.
fn plain(span: &PathSpan) -> Option<PathSpan> {
    match *span {
        PathSpan::Curve {
            plane,
            seg: seg @ (SketchSeg::Line { .. } | SketchSeg::Arc { .. }),
        } => Some(PathSpan::of_sketch(&plane, &seg)),
        PathSpan::Curve { .. } => span.space_bezier().map(PathSpan::Bezier),
        _ => Some(*span),
    }
}

/// The arc from `a` turned by `angle` about `axis` round `center`, ending where it ends.
fn arc_end(
    a: cad_values::Vec3,
    center: cad_values::Vec3,
    axis: cad_values::Vec3,
    angle: f64,
) -> cad_values::Vec3 {
    PathSpan::Arc {
        a,
        center,
        axis,
        angle,
    }
    .end()
}

/// A Bézier span's control points split at `t`: each half's, or `None` for one with no span.
fn bezier_halves(ctrl: &[HPoint], t: f64) -> Option<(SpaceBezier, SpaceBezier)> {
    let (l, r) = split(ctrl, t);
    Some((SpaceBezier::new(&l)?, SpaceBezier::new(&r)?))
}

impl OpenSeg for PathSpan {
    type At = cad_values::Vec3;
    fn start(&self) -> Self::At {
        PathSpan::start(self)
    }
    fn end(&self) -> Self::At {
        PathSpan::end(self)
    }
    fn point_at(&self, t: f64) -> Self::At {
        match *self {
            PathSpan::Line { a, b } => a + (b - a) * t,
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => arc_end(a, center, axis, angle * t),
            PathSpan::Bezier(b) => b.point(t).unwrap_or_else(|| b.start()),
            // (the match holds no sketch curves: [`plain`])
            PathSpan::Curve { .. } => plain(self)
                .filter(|p| !matches!(p, PathSpan::Curve { .. }))
                .map_or_else(|| PathSpan::start(self), |p| p.point_at(t)),
        }
    }
    fn apart(a: Self::At, b: Self::At) -> f64 {
        v3(a).distance(v3(b))
    }
    fn length(&self) -> f64 {
        PathSpan::length(self).unwrap_or(0.0)
    }
    fn halves(&self, t: f64) -> Option<(Self, Self)> {
        match *self {
            PathSpan::Line { a, b } => {
                let m = a + (b - a) * t;
                Some((PathSpan::Line { a, b: m }, PathSpan::Line { a: m, b }))
            }
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => Some((
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle: angle * t,
                },
                PathSpan::Arc {
                    a: arc_end(a, center, axis, angle * t),
                    center,
                    axis,
                    angle: angle * (1.0 - t),
                },
            )),
            PathSpan::Bezier(b) => {
                let (l, r) = bezier_halves(b.ctrl(), t)?;
                Some((PathSpan::Bezier(l), PathSpan::Bezier(r)))
            }
            PathSpan::Curve { .. } => plain(self)
                .filter(|p| !matches!(p, PathSpan::Curve { .. }))?
                .halves(t),
        }
    }
    fn cut(&self, ts: &[f64]) -> Option<Vec<Self>> {
        let mut out = Vec::new();
        let (mut rest, mut done) = (*self, 0.0);
        for &t in ts {
            if !(t > done && t < 1.0) {
                return None;
            }
            // The rest runs from `done` to 1 of the piece, on its parameter moved linearly.
            let (piece, after) = rest.halves((t - done) / (1.0 - done))?;
            out.push(piece);
            rest = after;
            done = t;
        }
        out.push(rest);
        Some(out)
    }
    fn reversed(&self) -> Self {
        PathSpan::reversed(self)
    }
    /// Each end's own direction, as a planar piece's is found: the derivative there, else (a
    /// Bézier whose end derivative vanishes) towards the first control point apart from that
    /// end, else along the chord.
    fn direction(&self, end: bool) -> Vec3 {
        let unit = |q: Vec3| {
            let l = q.length();
            (l > 0.0 && l.is_finite()).then(|| q * (1.0 / l))
        };
        let own = match *self {
            PathSpan::Bezier(b) => b
                .derivative(if end { 1.0 } else { 0.0 })
                .and_then(|d| unit(v3(d)))
                .or_else(|| {
                    let c: Vec<Vec3> = b
                        .ctrl()
                        .iter()
                        .filter_map(|h| h.project())
                        .map(v3)
                        .collect();
                    if end {
                        let last = *c.last()?;
                        c.iter().rev().skip(1).find_map(|q| unit(last - *q))
                    } else {
                        let first = *c.first()?;
                        c.iter().skip(1).find_map(|q| unit(*q - first))
                    }
                }),
            _ => self.tangents().map(|(s, e)| v3(if end { e } else { s })),
        };
        own.or_else(|| unit(v3(PathSpan::end(self)) - v3(PathSpan::start(self))))
            .unwrap_or_else(|| Vec3::new(0.0, 0.0, 0.0))
    }
    fn nearest(&self, p: Self::At) -> (f64, f64) {
        const SAMPLES: usize = 64;
        let d = |t: f64| Self::apart(self.point_at(t), p);
        let t = if let PathSpan::Line { a, b } = *self {
            let (ab, ap) = (v3(b) - v3(a), v3(p) - v3(a));
            let l2 = ab.length_squared();
            if l2 > 0.0 {
                (ap.dot(ab) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            }
        } else {
            // The nearest of evenly spaced parameters, then a golden-section search in the spans
            // either side of it, as a planar free-form piece's nearest point is found.
            let k = (0..=SAMPLES)
                .min_by(|a, b| {
                    d(*a as f64 / SAMPLES as f64).total_cmp(&d(*b as f64 / SAMPLES as f64))
                })
                .unwrap_or(0);
            let step = 1.0 / SAMPLES as f64;
            let (mut lo, mut hi) = (
                (k as f64 * step - step).max(0.0),
                (k as f64 * step + step).min(1.0),
            );
            let g = 0.5 * (5f64.sqrt() - 1.0);
            for _ in 0..80 {
                let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
                if d(x) < d(y) {
                    hi = y;
                } else {
                    lo = x;
                }
            }
            0.5 * (lo + hi)
        };
        (t, d(t))
    }
    fn finite(&self) -> bool {
        let finite = |q: cad_values::Vec3| q.x.is_finite() && q.y.is_finite() && q.z.is_finite();
        finite(PathSpan::start(self))
            && finite(PathSpan::end(self))
            && PathSpan::length(self).is_some()
    }
}

impl OpenSection for SpaceSection {
    type Seg = PathSpan;
    fn segs(&self) -> &[PathSpan] {
        &self.spans
    }
    fn world(&self, p: cad_values::Vec3) -> Vec3 {
        v3(p)
    }
    fn framed(&self) -> bool {
        true
    }
}

/// The sections with every sketch curve as the match holds it ([`plain`]); `None` for one that
/// does not evaluate.
fn plain_sections(sections: &[SpaceSection]) -> Option<Vec<SpaceSection>> {
    sections
        .iter()
        .map(|s| {
            Some(SpaceSection {
                spans: s.spans.iter().map(plain).collect::<Option<_>>()?,
            })
        })
        .collect()
}

fn not_evaluated() -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason: "an open loft section has a piece that does not evaluate",
    }
}

/// The loft's open sections in space, given in loft order, matched as planar ones are
/// ([`super::match_open_loft_sections`], whose notes say how): each turned to run the way the
/// one before it does, cut at the connectors and given the same number of runs in every strip
/// between them. `joins[s][i]` says piece `i` of section `s` comes from the drawn curve of the
/// piece before it (empty: none does). A connector's point on a section is a piece and the
/// fraction of that piece's own parameter (the module notes say which).
///
/// # Errors
/// As the planar match's: `InvalidInput` for no sections, a section with no pieces or a piece
/// that does not evaluate; [`crate::error::sweep::SweepFailure::LoftMatchTooLarge`] for a
/// section past `max_segments`; the connector refusals (off a section, coinciding, crossing).
///
/// `by_rounding` as the planar match's.
pub fn match_open_space_loft_sections(
    sections: &[SpaceSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    max_segments: usize,
    by_rounding: bool,
) -> Result<SpaceLoftMatch> {
    let given = plain_sections(sections).ok_or_else(not_evaluated)?;
    let (matched, shown) = matched_open(&given, joins, connectors, max_segments, by_rounding)?;
    Ok(SpaceLoftMatch {
        sections: matched
            .into_iter()
            .map(|(spans, from, joins)| SpaceMatchedSection { spans, from, joins })
            .collect(),
        shown,
    })
}

/// A matched piece as the exact curve the skin takes it as.
fn piece_curve(span: &PathSpan) -> Option<runs::SectionCurve> {
    let spans: Vec<Vec<[f64; 4]>> = span_beziers(span)?
        .iter()
        .map(|b| b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect())
        .collect();
    spans_curve(&spans)
}

/// How far along `spans`, end to end, the point `at` of them is.
fn length_to(spans: &[PathSpan], at: SectionPoint) -> Option<f64> {
    let before: f64 = spans.get(..at.piece)?.iter().map(OpenSeg::length).sum();
    let span = spans.get(at.piece)?;
    let part = if at.fraction <= 0.0 {
        0.0
    } else if at.fraction >= 1.0 {
        OpenSeg::length(span)
    } else {
        OpenSeg::length(&span.halves(at.fraction)?.0)
    };
    Some(before + part)
}

/// Whether the match runs a section, given as `given`, the other way round: told by the order of
/// its pieces, or where all are part of one by the end the first of them leaves.
fn turned(given: &[PathSpan], (spans, from, _): &Matched<PathSpan>) -> bool {
    let first = from.first().and_then(|f| f.first());
    let last = from.last().and_then(|f| f.last());
    if let Some((a, b)) = first.zip(last).filter(|(a, b)| a != b) {
        return a > b;
    }
    let (Some(m), Some(g)) = (spans.first(), given.first()) else {
        return false;
    };
    let off = |p: cad_values::Vec3, d: Vec3| {
        v3(PathSpan::start(m)).distance(v3(p)) + m.direction(false).distance(d)
    };
    off(PathSpan::end(g), g.direction(true) * -1.0) < off(PathSpan::start(g), g.direction(false))
}

/// How far along a section, in the way the match runs it, the point `at` of it as given is.
fn along_match(given: &[PathSpan], turned: bool, at: SectionPoint) -> Option<f64> {
    let along = length_to(given, at)?;
    if turned {
        Some(given.iter().map(OpenSeg::length).sum::<f64>() - along)
    } else {
        Some(along)
    }
}

/// Of the places a section passes a point at, the one looked for: that `want` along the section.
/// The first of places as good.
struct Sought<T> {
    want: f64,
    best: Option<(T, f64)>,
}

impl<T> Sought<T> {
    fn new(want: f64) -> Self {
        Self { want, best: None }
    }

    /// The place `place`, `along` the section.
    fn offer(&mut self, place: T, along: f64) {
        let off = (along - self.want).abs();
        let same = 1e-9 * self.want.abs().max(1.0);
        if self.best.as_ref().is_none_or(|b| off < b.1 - same) {
            self.best = Some((place, off));
        }
    }
}

/// The places of `p` on a run's curve (parameter and gap), the nearest first ([`passes`]).
fn run_passes(c: &NCurve, p: Vec3, within: f64) -> Vec<(f64, f64)> {
    let ends = c.knots().first().copied().zip(c.knots().last().copied());
    let (Some(found), Some(ends)) = (nearest_on_curve(c, p), ends) else {
        return Vec::new();
    };
    let mut breaks = c.knots().to_vec();
    breaks.dedup();
    let spans = breaks.len().saturating_sub(1);
    passes(found, ends, spans, p, within, |t| eval_at(c, t))
}

/// The points a loft through open sections in space pairs with `point` on section `section`: one
/// on every section, in loft order (`point` itself on its own). As for planar sections
/// ([`super::super::points::paired_points`]), the sections are matched as
/// [`match_open_space_loft_sections`] matches them with `connectors`, and their matched pieces
/// made into runs as the skin takes them ([`runs::loft_runs`]): a spline is one run of several
/// pieces, so the sections need not have as many pieces. The point is found on the run it lies on,
/// and each other section's is its run of the same column at the same parameter, on a given piece
/// that run is made of. Where a section is at one point twice (it crosses itself, or a loop of it
/// ends where it starts), the place meant is told by how far along the section it is, on the
/// point's own section and on every other. `None` for a section or a piece that is not there, or
/// runs refused (that cannot be brought to one count).
///
/// # Errors
/// Those of the match, and `InvalidInput` for a fraction not in [0, 1].
pub fn space_paired_points(
    sections: &[SpaceSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    section: usize,
    point: SectionPoint,
    max_segments: usize,
    by_rounding: bool,
) -> Result<Option<Vec<SectionPoint>>> {
    if !(0.0..=1.0).contains(&point.fraction) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section point is not at a fraction from 0 to 1",
        });
    }
    let given = plain_sections(sections).ok_or_else(not_evaluated)?;
    let Some(own) = given.get(section).and_then(|s| s.spans.get(point.piece)) else {
        return Ok(None);
    };
    let at = v3(own.point_at(point.fraction));
    let within = MIN_EDGE * at.length().max(1.0);
    let (matched, _) = matched_open(&given, joins, connectors, max_segments, by_rounding)?;
    let run_sections: Option<Vec<runs::RunSection>> = matched
        .iter()
        .map(|(spans, _, joins)| {
            Some(runs::RunSection {
                pieces: spans.iter().map(piece_curve).collect::<Option<_>>()?,
                joins: joins.clone(),
            })
        })
        .collect();
    let Some(Ok(columns)) = run_sections.map(|s| runs::loft_runs(&s, false, true, by_rounding))
    else {
        return Ok(None);
    };
    // The given pieces of section `k` that `run` is made of.
    let pieces_of = |k: usize, run: &runs::SectionRun| -> Vec<usize> {
        let from = matched.get(k).map_or(&[][..], |(_, from, _)| from);
        let pieces = run.pieces.iter().filter_map(|i| from.get(*i));
        pieces.flatten().copied().collect()
    };
    let back: Vec<bool> = given
        .iter()
        .zip(&matched)
        .map(|(sec, m)| turned(&sec.spans, m))
        .collect();
    let along_section =
        |k: usize, at: SectionPoint| along_match(&given.get(k)?.spans, back.get(k).copied()?, at);
    // The run the point is on, of those made of its own piece, and its place there.
    let Some(want) = along_section(section, point) else {
        return Ok(None);
    };
    let mut place: Sought<(usize, f64)> = Sought::new(want);
    let mut before = 0.0;
    for (r, run) in columns.get(section).into_iter().flatten().enumerate() {
        let measured = runs::Measured::new(&run.curve);
        let Some((c, measured)) = run_curve(&run.curve).zip(measured) else {
            return Ok(None);
        };
        if pieces_of(section, run).contains(&point.piece) {
            for (t, gap) in run_passes(&c, at, within) {
                if gap <= within {
                    place.offer((r, t), before + measured.to(t));
                }
            }
        }
        before += measured.total();
    }
    let Some(((r, t), _)) = place.best else {
        return Ok(None);
    };
    Ok(given
        .iter()
        .zip(&columns)
        .enumerate()
        .map(|(k, (sec, column))| {
            if k == section {
                return Some(point);
            }
            let run = column.get(r)?;
            let c = run_curve(&run.curve)?;
            let there = eval_at(&c, t)?;
            let q = cad_values::Vec3::new(there.x, there.y, there.z);
            let within = MIN_EDGE * there.length().max(1.0);
            // How far along its section that is.
            let mut want = runs::Measured::new(&run.curve)?.to(t);
            for earlier in column.iter().take(r) {
                want += runs::Measured::new(&earlier.curve)?.total();
            }
            let mut places: Vec<(SectionPoint, f64)> = Vec::new();
            for piece in pieces_of(k, run) {
                let span = sec.spans.get(piece)?;
                let found = span.nearest(q);
                let on_piece = if matches!(span, PathSpan::Line { .. }) {
                    vec![found]
                } else {
                    let on = |t: f64| Some(v3(span.point_at(t)));
                    passes(found, (0.0, 1.0), 2, there, within, on)
                };
                places.extend(
                    on_piece
                        .into_iter()
                        .map(|(fraction, gap)| (SectionPoint { piece, fraction }, gap)),
                );
            }
            // Only where the section is at the point: a place beside it is not the point.
            let nearest = places.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
            let mut place: Sought<SectionPoint> = Sought::new(want);
            for (at, _) in places.iter().filter(|p| p.1 <= nearest.max(within)) {
                place.offer(*at, along_section(k, *at)?);
            }
            place.best.map(|(at, _)| at)
        })
        .collect())
}

/// The point of a 3D `section` nearest the point `point`: the piece, the fraction of that
/// piece's own parameter (as [`match_open_space_loft_sections`] takes it), and the distance.
/// The first of pieces as near. `None` for a section with no pieces.
///
/// # Errors
/// `InvalidInput` for a point that is not finite or a piece that does not evaluate.
pub fn space_section_point_nearest(
    section: &SpaceSection,
    point: cad_values::Vec3,
) -> Result<Option<(SectionPoint, f64)>> {
    if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section point is not finite",
        });
    }
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, s) in section.spans.iter().enumerate() {
        let s = plain(s).filter(OpenSeg::finite).ok_or_else(not_evaluated)?;
        let (t, gap) = s.nearest(point);
        if best.is_none_or(|b| gap < b.2) {
            best = Some((i, t, gap));
        }
    }
    Ok(best.map(|(piece, fraction, gap)| (SectionPoint { piece, fraction }, gap)))
}

/// The fraction (0 to 1) of a curve drawn as the spans `spans`, end to end, nearest the point
/// `point`, and how far the curve is from it there: the inverse of [`space_curve_point`], each
/// span the same part of the fraction, so the point at fraction `t` of span `i` of `n` is at
/// `(i + t) / n`. The first of spans as near. `None` for no spans.
///
/// # Errors
/// `InvalidInput` for a point that is not finite or a span that does not evaluate.
pub fn space_curve_fraction(
    spans: &[PathSpan],
    point: cad_values::Vec3,
) -> Result<Option<(f64, f64)>> {
    let section = SpaceSection {
        spans: spans.to_vec(),
    };
    let n = spans.len() as f64;
    Ok(space_section_point_nearest(&section, point)?
        .map(|(p, gap)| (((p.piece as f64 + p.fraction) / n).clamp(0.0, 1.0), gap)))
}

/// The point at `fraction` (0 to 1) of a curve drawn as the spans `spans`, end to end: each span
/// takes the same part of the fraction, at its own parameter (as a connector's point on a planar
/// sketch curve of several pieces is placed). `None` for no spans, a fraction that is not a
/// number, or a span that does not evaluate.
#[must_use]
pub fn space_curve_point(spans: &[PathSpan], fraction: f64) -> Option<cad_values::Vec3> {
    if spans.is_empty() || !fraction.is_finite() {
        return None;
    }
    let (piece, t) = super::super::points::share(spans.len(), fraction);
    let span = plain(spans.get(piece)?)?;
    let q = span.point_at(t);
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::sweep::SweepFailure;
    use cad_values::{Plane, Vec2, Vec3 as V};

    fn v(x: f64, y: f64, z: f64) -> V {
        V::new(x, y, z)
    }

    fn line(a: V, b: V) -> PathSpan {
        PathSpan::Line { a, b }
    }

    /// The polyline through `pts`, one line a piece.
    fn polyline(pts: &[V]) -> SpaceSection {
        SpaceSection {
            spans: pts.windows(2).map(|w| line(w[0], w[1])).collect(),
        }
    }

    fn point(piece: usize, fraction: f64) -> SectionPoint {
        SectionPoint { piece, fraction }
    }

    fn near(a: V, b: V) -> bool {
        v3(a).distance(v3(b)) < 1e-9
    }

    /// Each matched section's vertices: its pieces' starts and the last one's end.
    fn vertices(s: &SpaceMatchedSection) -> Vec<V> {
        let mut out: Vec<V> = s.spans.iter().map(PathSpan::start).collect();
        out.extend(s.spans.last().map(PathSpan::end));
        out
    }

    fn assert_vertices(s: &SpaceMatchedSection, want: &[V]) {
        let got = vertices(s);
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(near(*g, *w), "{got:?} != {want:?}");
        }
        // end to end
        for w in s.spans.windows(2) {
            assert!(near(w[0].end(), w[1].start()), "{:?}", s.spans);
        }
    }

    /// Two open zig-zag polylines in space, A through (0,0,0), (10,0,2), (20,0,0), (30,0,2),
    /// (40,0,0) and B the same at y = 20, with one connector from A's second vertex (the end of
    /// piece 0) to B's third (the end of piece 1). The connector bounds two strips: before it A
    /// has one run and B two, so A's is halved at (5,0,1); after it A has three and B two, so
    /// B's longer run is halved (both are 2 √26 long: the last of equal ones, from (30,20,2) to
    /// (40,20,0), at (35,20,1)). The matched sections have five pieces each, and their vertex 2
    /// pairs A's (10,0,2) with B's (20,20,0), which the loft's edge then joins.
    #[test]
    fn a_connector_pairs_zig_zags_in_space_strip_by_strip() {
        let a = polyline(&[
            v(0., 0., 0.),
            v(10., 0., 2.),
            v(20., 0., 0.),
            v(30., 0., 2.),
            v(40., 0., 0.),
        ]);
        let b = polyline(&[
            v(0., 20., 0.),
            v(10., 20., 2.),
            v(20., 20., 0.),
            v(30., 20., 2.),
            v(40., 20., 0.),
        ]);
        let m = match_open_space_loft_sections(
            &[a, b],
            &[],
            &[vec![point(0, 1.0), point(1, 1.0)]],
            100,
            false,
        )
        .unwrap();
        assert_vertices(
            &m.sections[0],
            &[
                v(0., 0., 0.),
                v(5., 0., 1.),
                v(10., 0., 2.),
                v(20., 0., 0.),
                v(30., 0., 2.),
                v(40., 0., 0.),
            ],
        );
        assert_vertices(
            &m.sections[1],
            &[
                v(0., 20., 0.),
                v(10., 20., 2.),
                v(20., 20., 0.),
                v(30., 20., 2.),
                v(35., 20., 1.),
                v(40., 20., 0.),
            ],
        );
        // Each piece is part of the given piece it says.
        assert_eq!(
            m.sections[0].from,
            vec![vec![0], vec![0], vec![1], vec![2], vec![3]]
        );
        assert_eq!(
            m.sections[1].from,
            vec![vec![0], vec![1], vec![2], vec![3], vec![3]]
        );
        assert!(m.sections.iter().all(|s| s.joins.iter().all(|j| !j)));
        // The connector is shown at vertex 2, at its points as given.
        let c = m.shown.iter().find(|c| c.connector == Some(0)).unwrap();
        assert_eq!(c.vertex, 2);
        assert_eq!(c.points, vec![point(0, 1.0), point(1, 1.0)]);
    }

    /// A line from (12.028, 21.147, -3.243) to (25.282, 21.053, -0.094), a connector at 0.141 of
    /// it, against three lines right of the connector on the other section: the line's rest is cut
    /// in half, and then the last of its two halves, which are equally long, whatever a hair more
    /// or less at the connector does to the rounding of their lengths (#38790). So its cuts are at
    /// a half and three quarters of the rest.
    #[test]
    fn equal_halves_are_cut_the_same_way_however_the_connector_is_rounded() {
        let (a, b) = (v(12.028, 21.147, -3.243), v(25.282, 21.053, -0.094));
        let other = polyline(&[
            v(0., 0., 0.),
            v(10., 0., 0.),
            v(20., 0., 3.),
            v(30., 0., 0.),
            v(40., 0., 5.),
        ]);
        let one = SpaceSection {
            spans: vec![line(a, b)],
        };
        for i in -200..=200 {
            let at = 0.141 + f64::from(i) * 1e-9;
            let m = match_open_space_loft_sections(
                &[other.clone(), one.clone()],
                &[],
                &[vec![point(0, 1.0), point(0, at)]],
                100,
                false,
            )
            .unwrap();
            let on = |t: f64| a + (b - a) * t;
            let rest = |part: f64| on(at + (1.0 - at) * part);
            assert_vertices(&m.sections[1], &[a, on(at), rest(0.5), rest(0.75), b]);
        }
    }

    /// Splines without weights cut at a connector, halved, and made tangent to one another across
    /// the sections, keep weights of exactly 1 whatever the connector's rounding: a weight a
    /// rounding off 1 made the skin space its sections by another rule (#38790).
    #[test]
    fn plain_splines_stay_plain_however_the_connector_is_rounded() {
        let spline = |p: [(f64, f64, f64); 4]| {
            PathSpan::Bezier(SpaceBezier::cubic(p.map(|(x, y, z)| v(x, y, z))).unwrap())
        };
        let a = SpaceSection {
            spans: vec![spline([
                (0.0, 1.604, 1.497),
                (19.5008, 1.1237, 14.0917),
                (-10.6368, 0.8835, 14.0917),
                (8.864, 0.163, 2.964),
            ])],
        };
        let b = SpaceSection {
            spans: vec![
                spline([
                    (0.0, 21.284, -3.768),
                    (15.4264, 20.5543, 11.9865),
                    (-8.4144, 20.1895, 11.9865),
                    (7.012, 19.095, 3.988),
                ]),
                line(v(7.012, 19.095, 3.988), v(29.877, 18.204, 0.842)),
            ],
        };
        let mut tangent = 0;
        for i in -200..=200 {
            let d = f64::from(i) * 1e-9;
            let m = match_open_space_loft_sections(
                &[a.clone(), b.clone()],
                &[],
                &[vec![point(0, 0.653 - d), point(1, 0.546 + d)]],
                100,
                false,
            )
            .unwrap();
            let sections: Vec<runs::RunSection> = m
                .sections
                .iter()
                .map(|s| runs::RunSection {
                    pieces: s.spans.iter().map(|s| piece_curve(s).unwrap()).collect(),
                    joins: s.joins.clone(),
                })
                .collect();
            for run in runs::loft_runs(&sections, false, true, false)
                .unwrap()
                .iter()
                .flatten()
            {
                tangent += usize::from(run.curve.degree > 3);
                assert!(run.curve.points.iter().all(|h| h[3] == 1.0), "{i}: {run:?}");
            }
        }
        // (the case is one the runs are recomposed in)
        assert!(tangent > 0);
    }

    /// The planar match's own case (`open_sections_pair_strip_by_strip_at_a_connector`: a line
    /// cut in two at x = 60 on z = 0 and one line on z = 40, a connector at 0.5 of the first's
    /// first piece and 0.25 of the second) given as spans in space matches as it does there: the
    /// connector at (30, 0) and (20, 12.5), the second section's rest halved at (50, 16.25).
    #[test]
    fn spans_in_space_match_as_the_planar_sections_they_are() {
        let first = polyline(&[v(0., 0., 0.), v(60., 0., 0.), v(100., 0., 0.)]);
        let second = polyline(&[v(0., 10., 40.), v(80., 20., 40.)]);
        let m = match_open_space_loft_sections(
            &[first, second],
            &[],
            &[vec![point(0, 0.5), point(0, 0.25)]],
            100,
            false,
        )
        .unwrap();
        assert_vertices(
            &m.sections[0],
            &[
                v(0., 0., 0.),
                v(30., 0., 0.),
                v(60., 0., 0.),
                v(100., 0., 0.),
            ],
        );
        assert_vertices(
            &m.sections[1],
            &[
                v(0., 10., 40.),
                v(20., 12.5, 40.),
                v(50., 16.25, 40.),
                v(80., 20., 40.),
            ],
        );
    }

    /// A quarter circle of radius 10 round the z axis from (10,0,0), cut by a connector at half
    /// its parameter, is cut at 45°, (5√2, 5√2, 0): two arcs of π/4 each, the second starting
    /// there; the other section, a line from (0,0,30) to (0,10,30), is cut at its half, (0,5,30).
    #[test]
    fn an_arc_is_cut_by_its_angle() {
        let arc = SpaceSection {
            spans: vec![PathSpan::Arc {
                a: v(10., 0., 0.),
                center: v(0., 0., 0.),
                axis: v(0., 0., 1.),
                angle: std::f64::consts::FRAC_PI_2,
            }],
        };
        let other = polyline(&[v(10., 0., 30.), v(0., 10., 30.)]);
        let m = match_open_space_loft_sections(
            &[arc, other],
            &[],
            &[vec![point(0, 0.5), point(0, 0.5)]],
            100,
            false,
        )
        .unwrap();
        let h = 5.0 * 2f64.sqrt();
        assert_vertices(
            &m.sections[0],
            &[v(10., 0., 0.), v(h, h, 0.), v(0., 10., 0.)],
        );
        for s in &m.sections[0].spans {
            let PathSpan::Arc { angle, center, .. } = s else {
                panic!("{s:?}")
            };
            assert!((angle - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
            assert!(near(*center, v(0., 0., 0.)));
        }
        assert_vertices(
            &m.sections[1],
            &[v(10., 0., 30.), v(5., 5., 30.), v(0., 10., 30.)],
        );
    }

    /// A cubic Bézier span cut at half its parameter is cut at its de Casteljau midpoint,
    /// (P0 + 3 P1 + 3 P2 + P3) / 8, and the halves are exactly its halves: the first's control
    /// points P0, (P0 + P1)/2, (P0 + 2 P1 + P2)/4 and the midpoint.
    #[test]
    fn a_bezier_span_is_cut_by_de_casteljau() {
        let p = [
            v(0., 0., 0.),
            v(10., 0., 10.),
            v(20., 10., 10.),
            v(30., 10., 0.),
        ];
        let bez = SpaceSection {
            spans: vec![PathSpan::Bezier(SpaceBezier::cubic(p).unwrap())],
        };
        let other = polyline(&[v(0., 40., 0.), v(30., 40., 0.)]);
        let m = match_open_space_loft_sections(
            &[bez, other],
            &[],
            &[vec![point(0, 0.5), point(0, 0.5)]],
            100,
            false,
        )
        .unwrap();
        let mid = (p[0] + p[1] * 3.0 + p[2] * 3.0 + p[3]) * 0.125;
        assert_vertices(&m.sections[0], &[p[0], mid, p[3]]);
        let PathSpan::Bezier(first) = m.sections[0].spans[0] else {
            panic!()
        };
        let want = [
            p[0],
            (p[0] + p[1]) * 0.5,
            (p[0] + p[1] * 2.0 + p[2]) * 0.25,
            mid,
        ];
        for (q, w) in first.ctrl().iter().zip(want) {
            assert!(near(q.project().unwrap(), w), "{:?}", first.ctrl());
        }
    }

    /// A section given the other way round is turned to run as the one before it, and its
    /// connector's place turned with it: B from (40,20,0) back to (0,20,0) with the connector
    /// at the end of its piece 2 (the vertex (20,20,0)) matches as the forward B does with the
    /// connector at the end of piece 1.
    #[test]
    fn a_section_given_backwards_is_turned_with_its_connector() {
        let a = polyline(&[
            v(0., 0., 0.),
            v(10., 0., 2.),
            v(20., 0., 0.),
            v(30., 0., 2.),
            v(40., 0., 0.),
        ]);
        let back = polyline(&[
            v(40., 20., 0.),
            v(30., 20., 2.),
            v(20., 20., 0.),
            v(10., 20., 2.),
            v(0., 20., 0.),
        ]);
        let m = match_open_space_loft_sections(
            &[a, back],
            &[],
            &[vec![point(0, 1.0), point(2, 0.0)]],
            100,
            false,
        )
        .unwrap();
        assert_vertices(
            &m.sections[1],
            &[
                v(0., 20., 0.),
                v(10., 20., 2.),
                v(20., 20., 0.),
                v(30., 20., 2.),
                v(35., 20., 1.),
                v(40., 20., 0.),
            ],
        );
        assert_eq!(
            m.shown
                .iter()
                .find(|c| c.connector == Some(0))
                .unwrap()
                .vertex,
            2
        );
    }

    /// Zig-zags A of two lines and B of three without connectors: A's last (as long as its first)
    /// is halved at (15,0,1), so B's (20,20,0) pairs with that; every joint between runs is
    /// shown. Half way along B's last line, (25,20,1), lies half way along A's last half, at
    /// three quarters of its second line, (17.5,0,0.5). B drawn from its far end pairs alike.
    #[test]
    fn a_point_is_paired_as_the_loft_pairs_it() {
        let a = polyline(&[v(0., 0., 0.), v(10., 0., 2.), v(20., 0., 0.)]);
        let b = [
            v(0., 20., 0.),
            v(10., 20., 2.),
            v(20., 20., 0.),
            v(30., 20., 2.),
        ];
        let mut back = b;
        back.reverse();
        for (b, piece) in [(polyline(&b), 2), (polyline(&back), 0)] {
            let both = [a.clone(), b];
            let shown = match_open_space_loft_sections(&both, &[], &[], 100, false)
                .unwrap()
                .shown;
            assert_eq!(
                shown.iter().map(|c| c.vertex).collect::<Vec<_>>(),
                [0, 1, 2, 3]
            );
            let pair = space_paired_points(&both, &[], &[], 1, point(piece, 0.5), 100, false)
                .unwrap()
                .unwrap();
            assert_eq!((pair[0].piece, pair[1]), (1, point(piece, 0.5)), "{pair:?}");
            assert!((pair[0].fraction - 0.75).abs() < 1e-12, "{pair:?}");
            assert!(
                space_paired_points(&both, &[], &[], 1, point(7, 0.5), 100, false)
                    .unwrap()
                    .is_none()
            );
            assert!(
                space_paired_points(&both, &[], &[], 1, point(0, f64::NAN), 100, false).is_err()
            );
        }
    }

    /// The cubic with control points (24,-9), (-8,13), (-8,-13), (24,9) is at (6,0) at a quarter
    /// and at three quarters of its parameter. Each pairs with its own share of a line beside it,
    /// also turned round, and so does the line's with the curve's.
    #[test]
    fn a_point_where_a_section_crosses_itself_is_paired_on_its_own_pass() {
        let ctrl = [(24., -9.), (-8., 13.), (-8., -13.), (24., 9.)]
            .map(|(x, y)| HPoint::weighted(v(x, y, 0.), 1.));
        let ring = PathSpan::Bezier(SpaceBezier::new(&ctrl).unwrap());
        for t in [0.25, 0.75] {
            assert!(near(ring.point_at(t), v(6., 0., 0.)), "{t}");
        }
        let beside = [v(0., 0., 50.), v(32., 0., 50.)];
        for ring_back in [false, true] {
            let curve = if ring_back { ring.reversed() } else { ring };
            for line_back in [false, true] {
                let [a, b] = beside;
                let line = if line_back { line(b, a) } else { line(a, b) };
                let both = [curve, line].map(|s| SpaceSection { spans: vec![s] });
                for t in [0.25, 0.5, 0.75, 0.9] {
                    let pair = space_paired_points(&both, &[], &[], 0, point(0, t), 100, false)
                        .unwrap()
                        .unwrap();
                    let u = pair[1].fraction;
                    let back = space_paired_points(&both, &[], &[], 1, point(0, u), 100, false)
                        .unwrap()
                        .unwrap();
                    assert!(
                        (back[0].fraction - t).abs() < 1e-6,
                        "{t}: {pair:?} {back:?}"
                    );
                    // the ends pair one way round or the other, whichever way the match turns
                    assert!(
                        (u - t).abs() < 1e-6 || (u - (1.0 - t)).abs() < 1e-6,
                        "{t}: {pair:?}"
                    );
                }
                let quarter = |t: f64| {
                    space_paired_points(&both, &[], &[], 0, point(0, t), 100, false)
                        .unwrap()
                        .unwrap()[1]
                        .fraction
                };
                assert!((quarter(0.25) + quarter(0.75) - 1.0).abs() < 1e-6);
                assert!((quarter(0.25) - quarter(0.75)).abs() > 0.49);
            }
        }
    }

    /// A smooth loop of two cubics from (10,0,0) round (-10,0,0) and back, with a line after it that
    /// goes on the way the loop ends, beside two lines. The loop's start pairs with the first
    /// line's start, its far side with that line's middle (its halves are alike), and its end with
    /// the line's end; places just inside its ends pair beside those. Both ways, and with the loop
    /// drawn from its other end.
    #[test]
    fn a_loops_start_and_its_end_are_told_apart() {
        let cubic = |p: [V; 4]| PathSpan::Bezier(SpaceBezier::cubic(p).unwrap());
        let forth = vec![
            cubic([
                v(10., 0., 0.),
                v(10., 8., 0.),
                v(-10., 8., 0.),
                v(-10., 0., 0.),
            ]),
            cubic([
                v(-10., 0., 0.),
                v(-10., -8., 0.),
                v(10., -8., 0.),
                v(10., 0., 0.),
            ]),
            line(v(10., 0., 0.), v(10., 30., 0.)),
        ];
        let back: Vec<PathSpan> = forth.iter().rev().map(PathSpan::reversed).collect();
        let beside = polyline(&[v(0., -40., 50.), v(10., 0., 50.), v(10., 30., 50.)]);
        for (spans, joined, drawn_back) in [
            (forth, vec![false, true, false], false),
            (back, vec![false, false, true], true),
        ] {
            let both = [beside.clone(), SpaceSection { spans }];
            let joins = [vec![], joined];
            // a place along the loop and its line: 0 the start, 1 the far side, 2 the end
            let on_loop = |piece: usize, t: f64| {
                if drawn_back {
                    point(2 - piece, 1.0 - t)
                } else {
                    point(piece, t)
                }
            };
            let place = |p: SectionPoint| {
                if drawn_back {
                    3.0 - (p.piece as f64 + p.fraction)
                } else {
                    p.piece as f64 + p.fraction
                }
            };
            let pair = |k: usize, p: SectionPoint| {
                space_paired_points(&both, &joins, &[], k, p, 100, false)
                    .unwrap()
                    .unwrap()
            };
            for (piece, t, want, within) in [
                (0, 0.0, 0.0, 1e-6),
                (0, 0.001, 0.0, 0.01),
                (0, 1.0, 0.5, 1e-6),
                (1, 0.0, 0.5, 1e-6),
                (1, 0.999, 1.0, 0.01),
                (1, 1.0, 1.0, 1e-6),
            ] {
                let p = pair(1, on_loop(piece, t));
                let got = p[0].piece as f64 + p[0].fraction;
                assert!((got - want).abs() < within, "{piece} {t}: {p:?}");
            }
            for (t, want) in [(0.0, 0.0), (0.5, 1.0), (1.0, 2.0)] {
                let p = pair(0, point(0, t));
                assert!((place(p[1]) - want).abs() < 1e-6, "{t}: {p:?}");
            }
        }
    }

    /// A line, a loop drawn as one cubic, and a line, beside three lines.
    fn loop_between_lines() -> [SpaceSection; 2] {
        let ring = [
            v(11., 0., 0.),
            v(0., 12., 0.),
            v(0., -12., 0.),
            v(11., 0., 0.),
        ];
        [
            polyline(&[
                v(0., 0., 50.),
                v(9., -3., 50.),
                v(19., 0., 50.),
                v(30., -3., 50.),
            ]),
            SpaceSection {
                spans: vec![
                    line(v(0., 0., 0.), ring[0]),
                    PathSpan::Bezier(SpaceBezier::cubic(ring).unwrap()),
                    line(ring[3], v(30., -3., 0.)),
                ],
            },
        ]
    }

    /// A connector at the end of a loop cuts there, as one at the start of the line after it does.
    /// So does one at the end of a section that ends in a loop, which is where the sections end
    /// anyway. Where the loop's end cannot pair (the other point is the joint before the loop), it
    /// is the loop's start, as before.
    #[test]
    fn a_connector_at_a_loops_end_is_at_its_end() {
        let matched = |both: &[SpaceSection], connectors: &[Vec<SectionPoint>]| {
            match_open_space_loft_sections(both, &[], connectors, 100, false)
                .unwrap()
                .sections
        };
        let both = loop_between_lines();
        assert_eq!(
            matched(&both, &[vec![point(1, 1.0), point(1, 1.0)]]),
            matched(&both, &[vec![point(2, 0.0), point(2, 0.0)]])
        );
        let two = both.map(|s| SpaceSection {
            spans: s.spans[..2].to_vec(),
        });
        assert_eq!(
            matched(&two, &[vec![point(1, 1.0), point(1, 1.0)]]),
            matched(&two, &[])
        );
        assert_eq!(
            matched(&two, &[vec![point(0, 1.0), point(1, 1.0)]]),
            matched(&two, &[vec![point(0, 1.0), point(1, 0.0)]])
        );
    }

    /// On a section that runs against the one before it, the joint the loft comes to first is the
    /// loop's end, and is shown as that; the next, the loop's start, is the end of the line drawn
    /// before it.
    #[test]
    fn a_turned_loops_joints_are_shown_at_their_own_ends() {
        let [beside, ring] = loop_between_lines();
        // drawn from (30,-3,0): the line, the loop as it was, the line
        let [first, ring, last] = ring.spans[..] else {
            panic!()
        };
        let drawn = SpaceSection {
            spans: vec![last.reversed(), ring, first.reversed()],
        };
        let shown = match_open_space_loft_sections(&[beside, drawn], &[], &[], 100, false)
            .unwrap()
            .shown;
        let on_drawn: Vec<SectionPoint> = shown.iter().map(|c| c.points[1]).collect();
        assert_eq!(
            on_drawn,
            [point(2, 1.0), point(1, 1.0), point(0, 1.0), point(0, 0.0)]
        );
    }

    /// Two connectors in one order on A and the other on B are refused as crossing, as on
    /// planar sections.
    #[test]
    fn crossing_connectors_are_refused_in_space_too() {
        let a = polyline(&[v(0., 0., 0.), v(10., 0., 2.), v(20., 0., 0.)]);
        let b = polyline(&[v(0., 20., 0.), v(10., 20., 2.), v(20., 20., 0.)]);
        let e = match_open_space_loft_sections(
            &[a, b],
            &[],
            &[
                vec![point(0, 0.5), point(1, 0.5)],
                vec![point(1, 0.5), point(0, 0.5)],
            ],
            100,
            false,
        )
        .unwrap_err();
        assert!(
            matches!(
                e.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Sweep(
                    SweepFailure::LoftConnectorsCross { .. }
                ))
            ),
            "{e:?}"
        );
    }

    /// A sketch arc on a tilted plane is the arc in space: cut at half its parameter at its
    /// angle's half. The plane through the origin with x = (1,0,0) and y = (0,√½,√½); the arc of
    /// radius 10 round the plane's origin from local (10, 0) a quarter turn: cut at local
    /// (5√2, 5√2), in space (5√2, 5, 5).
    #[test]
    fn a_sketch_curve_is_matched_as_the_curve_in_space() {
        let r = 0.5f64.sqrt();
        let plane = Plane {
            origin: v(0., 0., 0.),
            x: v(1., 0., 0.),
            y: v(0., r, r),
        };
        let seg = SketchSeg::Arc {
            center: Vec2::new(0., 0.),
            radius: 10.,
            start: 0.,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let tilted = SpaceSection {
            spans: vec![PathSpan::Curve { plane, seg }],
        };
        let other = polyline(&[v(10., 0., 30.), v(0., 10., 30.)]);
        let m = match_open_space_loft_sections(
            &[tilted, other],
            &[],
            &[vec![point(0, 0.5), point(0, 0.5)]],
            100,
            false,
        )
        .unwrap();
        let h = 5.0 * 2f64.sqrt();
        assert_vertices(
            &m.sections[0],
            &[v(10., 0., 0.), v(h, 5., 5.), v(0., 10. * r, 10. * r)],
        );
    }

    /// The nearest point of a section: on a line from (0,0,0) to (10,0,0) followed by one to
    /// (10,10,0), the point (3, 4, 0) is nearest piece 0 at 0.3, 4 away; (10, 7, 2) is on piece
    /// 1 at 0.7, 2 away; a point that is not finite is refused.
    #[test]
    fn the_nearest_point_of_a_section_in_space() {
        let s = polyline(&[v(0., 0., 0.), v(10., 0., 0.), v(10., 10., 0.)]);
        let (p, d) = space_section_point_nearest(&s, v(3., 4., 0.))
            .unwrap()
            .unwrap();
        assert_eq!(p.piece, 0);
        assert!(
            (p.fraction - 0.3).abs() < 1e-12 && (d - 4.0).abs() < 1e-12,
            "{p:?} {d}"
        );
        let (p, d) = space_section_point_nearest(&s, v(10., 7., 2.))
            .unwrap()
            .unwrap();
        assert_eq!(p.piece, 1);
        assert!(
            (p.fraction - 0.7).abs() < 1e-12 && (d - 2.0).abs() < 1e-12,
            "{p:?} {d}"
        );
        assert!(space_section_point_nearest(&s, v(f64::NAN, 0., 0.)).is_err());
        // A piece that runs to a point that is not finite does not evaluate, wherever it is.
        let bad = SpaceSection {
            spans: vec![
                line(v(0., 0., 0.), v(f64::NAN, 0., 0.)),
                line(v(0., 0., 0.), v(10., 0., 0.)),
            ],
        };
        assert!(space_section_point_nearest(&bad, v(3., 4., 0.)).is_err());
        assert!(
            space_section_point_nearest(&SpaceSection { spans: vec![] }, v(0., 0., 0.))
                .unwrap()
                .is_none()
        );
    }

    /// A curve drawn as two lines, (0,0,0) to (10,0,0) to (10,10,0), takes half the fraction
    /// each: 0.25 is the first's middle (5,0,0), 0.75 the second's (10,5,0), 1 the end; a
    /// fraction that is not a number, or no spans, has no point.
    #[test]
    fn a_curves_point_at_a_fraction_shares_it_among_its_spans() {
        let s = polyline(&[v(0., 0., 0.), v(10., 0., 0.), v(10., 10., 0.)]);
        assert!(near(
            space_curve_point(&s.spans, 0.25).unwrap(),
            v(5., 0., 0.)
        ));
        assert!(near(
            space_curve_point(&s.spans, 0.75).unwrap(),
            v(10., 5., 0.)
        ));
        assert!(near(
            space_curve_point(&s.spans, 1.0).unwrap(),
            v(10., 10., 0.)
        ));
        assert!(space_curve_point(&s.spans, f64::NAN).is_none());
        assert!(space_curve_point(&[], 0.5).is_none());
    }

    /// A curve drawn as two lines, (0,0,0) to (10,0,0) to (10,10,0): the point (5, 3, 0) is
    /// nearest the first's middle, fraction 0.5 · 1/2 = 0.25, 3 away; (12, 7.5, 0) the second's
    /// three quarters, (1 + 0.75)/2 = 0.875, 2 away; the end is 1. Each fraction's point is the
    /// point again ([`space_curve_point`]). No spans: none; a point that is not finite: refused.
    #[test]
    fn a_curves_fraction_nearest_a_point_is_its_points_inverse() {
        let s = polyline(&[v(0., 0., 0.), v(10., 0., 0.), v(10., 10., 0.)]);
        for (p, want, gap) in [
            (v(5., 3., 0.), 0.25, 3.0),
            (v(12., 7.5, 0.), 0.875, 2.0),
            (v(10., 10., 0.), 1.0, 0.0),
        ] {
            let (f, d) = space_curve_fraction(&s.spans, p).unwrap().unwrap();
            assert!(
                (f - want).abs() < 1e-12 && (d - gap).abs() < 1e-12,
                "{f} {d}"
            );
            let back = space_curve_point(&s.spans, f).unwrap();
            assert!(v3(back).distance(v3(p)) <= gap + 1e-12);
        }
        assert!(space_curve_fraction(&[], v(0., 0., 0.)).unwrap().is_none());
        assert!(space_curve_fraction(&s.spans, v(f64::NAN, 0., 0.)).is_err());
    }

    /// Each end of a piece has its own direction. The cubic with control points (0,0,0) twice,
    /// (10,0,0) and (20,0,0) has no derivative at its start (3 (P1 - P0) = 0), so its start runs
    /// towards the first control point apart from it, along +x; its end's derivative is
    /// 3 (P3 - P2) = (30,0,0), along +x too. A line's ends both run along it, and a line of no
    /// length has no direction.
    #[test]
    fn each_end_of_a_piece_in_space_has_its_own_direction() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let close = |a: Vec3, b: Vec3| a.distance(b) < 1e-12;
        let c = PathSpan::Bezier(
            SpaceBezier::cubic([v(0., 0., 0.), v(0., 0., 0.), v(10., 0., 0.), v(20., 0., 0.)])
                .unwrap(),
        );
        assert!(close(c.direction(false), x), "{:?}", c.direction(false));
        assert!(close(c.direction(true), x), "{:?}", c.direction(true));
        let l = line(v(1., 2., 3.), v(1., 2., 7.));
        let z = Vec3::new(0.0, 0.0, 1.0);
        assert!(close(l.direction(false), z) && close(l.direction(true), z));
        let dot = line(v(1., 2., 3.), v(1., 2., 3.));
        assert!(close(dot.direction(false), Vec3::new(0.0, 0.0, 0.0)));
    }
}
