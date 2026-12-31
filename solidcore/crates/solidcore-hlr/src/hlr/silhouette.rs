//! Silhouettes of curved faces: the curves where the surface normal is perpendicular to the
//! direction of sight. Recognised cylinders and cones give exact lines and spheres an exact
//! circle; other surfaces are contoured on a chart grid, each point refined onto the curve,
//! and the deviation of the chords from the curve is measured.

// Moved from SolidCraft's `crates/geom/src/hlr` as it was, so the move reads line for line against
// it: the pedantic restyling these would ask for waits for a change of its own. A comparison that
// is not true takes the refusing branch, so a NaN is refused too.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::cast_lossless,
    clippy::single_match_else,
    clippy::manual_let_else,
    clippy::semicolon_if_nothing_returned,
    clippy::type_complexity,
    clippy::match_same_arms,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::nonminimal_bool,
    clippy::option_if_let_else,
    clippy::map_unwrap_or,
    clippy::unnecessary_wraps,
    clippy::doc_markdown
)]

use super::curve::C3;
use super::surface::{Analytic, S3};
use super::trim::Trim;
use super::vec::{self, V3};
use super::CurveAccuracy;
use crate::math::det;
use crate::math::Vec3;

const TAU: f64 = std::f64::consts::TAU;

pub(crate) struct Sil {
    pub curve: C3,
    pub acc: CurveAccuracy,
    /// Parameter ranges of `curve` that lie inside the face.
    pub ranges: Vec<[f64; 2]>,
    /// Parameters of `curve` where it passes from in front to behind on its own surface (see
    /// [`S3::rev_silhouette`]): its visibility can change there with no crossing to cut it at.
    pub turns: Vec<f64>,
    /// How far `curve` lies off the face besides `acc`, where the outline is one of the face's
    /// edges ([`outline_on_edge`]); 0 for a traced one.
    pub off: f64,
}

/// A strip of a plane where a straight silhouette is suppressed, for example where a cut
/// on either side of a section jog hides an apparent contour between the cut faces.
#[derive(Clone)]
pub struct SilhouetteClip {
    pub(super) origin: Vec3,
    along: Vec3,
    up: Vec3,
    normal: Vec3,
    width: f64,
    heights: Vec<[f64; 2]>,
    tolerance: f64,
}

impl SilhouetteClip {
    /// An estimate of the heap the clip holds, itself included.
    pub(crate) fn heap_bytes(&self) -> usize {
        size_of::<SilhouetteClip>() + self.heights.capacity() * size_of::<[f64; 2]>()
    }
}

impl SilhouetteClip {
    /// The strip spans from `start` to `end` along its base, and across sorted disjoint
    /// `heights` along `up`. The two directions must be perpendicular.
    #[must_use]
    pub fn new(
        start: Vec3,
        end: Vec3,
        up: Vec3,
        heights: Vec<[f64; 2]>,
        tolerance: f64,
    ) -> Option<Self> {
        let base = end - start;
        let along = base.normalized()?;
        let up = up.normalized()?;
        if along.dot(up).abs() > 1e-9
            || !(tolerance.is_finite() && tolerance >= 0.0)
            || !heights
                .iter()
                .all(|&[lo, hi]| lo.is_finite() && hi.is_finite() && lo < hi)
            || !heights
                .windows(2)
                .all(|w| matches!(w, [[_, hi], [lo, _]] if hi <= lo))
        {
            return None;
        }
        Some(Self {
            origin: start,
            along,
            up,
            normal: along.cross(up),
            width: base.len(),
            heights,
            tolerance,
        })
    }

    /// Keep the parts of a line's sorted, disjoint parameter ranges that fall outside the
    /// strip. Parameters run from 0 at `a` to 1 at `b`, with all ranges inside [0, 1].
    #[must_use]
    pub fn remaining(&self, a: Vec3, b: Vec3, ranges: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
        if ranges.is_empty() {
            return ranges;
        }
        let (a, b) = (a - self.origin, b - self.origin);
        if !(self.normal.dot(a).abs() <= self.tolerance
            && self.normal.dot(b).abs() <= self.tolerance)
        {
            return ranges;
        }
        let local = |p: Vec3| Vec3::new(0.0, self.along.dot(p), self.up.dot(p));
        let (p, d) = (local(a), local(b - a));
        let len = (b - a).len();
        if !(len.is_finite() && len > 0.) {
            return ranges;
        }
        let tol = self.tolerance;
        let mut cuts: Vec<_> = self
            .heights
            .iter()
            .filter_map(|&[lo, hi]| {
                let low = Vec3::new(0.0, -tol, lo);
                let high = Vec3::new(0.0, self.width + tol, hi);
                super::slab(p, d, low, high).filter(|&[lo, hi]| lo < hi)
            })
            .collect();
        if cuts.is_empty() {
            return ranges;
        }
        // The heights map to parameters in reverse order when the silhouette runs down.
        if d.z < 0.0 {
            cuts.reverse();
        }
        let eps = tol / len;
        let mut kept = Vec::new();
        for [lo, hi] in ranges {
            let first = cuts.partition_point(|&[_, end]| end <= lo);
            if cuts.get(first).is_none_or(|&[start, _]| start >= hi) {
                kept.push([lo, hi]);
                continue;
            }
            let mut cursor = lo;
            for &[a, b] in cuts
                .iter()
                .skip(first)
                .take_while(|&&[start, _]| start < hi)
            {
                if a > cursor + eps {
                    kept.push([cursor, a]);
                }
                cursor = cursor.max(b);
            }
            if hi > cursor + eps {
                kept.push([cursor, hi]);
            }
        }
        kept
    }
}

fn perp(a: Vec3) -> Vec3 {
    a.any_perp().normalized().unwrap_or(Vec3::new(1., 0., 0.))
}

/// Axial extent of the faces' boundaries relative to `p` along `a`.
fn extent(parts: &[(&S3, &Trim)], p: Vec3, a: Vec3) -> (f64, f64) {
    parts
        .iter()
        .flat_map(|(_, trim)| {
            // Every sample of the boundary: each chord's start, and each chord's end.
            let mut points = trim.chord_starts();
            points.extend(trim.boundary_chords().map(|(_, end)| end));
            points
        })
        .fold((f64::MAX, f64::MIN), |(lo, hi), q| {
            let t = (q - p).dot(a);
            (lo.min(t), hi.max(t))
        })
}

/// Silhouettes of a set of faces on one surface (`parts`: each face's chart and trim, all
/// recognised as `an`): traced once and kept where they lie on any of the faces, so a
/// silhouette along a seam between them is one curve. `stop` is asked before each face a
/// curve is trimmed to; once it answers true the work ends and `out` is incomplete.
pub(crate) fn silhouettes(
    parts: &[(&S3, &Trim)],
    an: Analytic,
    d: Vec3,
    out: &mut Vec<Sil>,
    stop: &dyn Fn() -> bool,
) {
    let Some(&(s, trim)) = parts.first() else {
        return;
    };
    let mut push = |curve: C3, acc: CurveAccuracy, turns: Vec<f64>| {
        // A traced curve's chords stand up to their deviation off the surface.
        let slack = match acc {
            CurveAccuracy::Sampled {
                max_sample_deviation_mm: dev,
            } => dev,
            _ => 0.,
        };
        let mut ranges: Vec<[f64; 2]> = Vec::new();
        for (s, trim) in parts {
            if stop() {
                return;
            }
            ranges.extend(inside_ranges(&curve, s, trim, slack));
        }
        ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let [t0, t1] = curve.domain();
        let mut merged: Vec<[f64; 2]> = Vec::new();
        for r in ranges {
            match merged.last_mut() {
                Some(last) if r[0] <= last[1] + 1e-12 * (t1 - t0) => last[1] = last[1].max(r[1]),
                _ => merged.push(r),
            }
        }
        if !merged.is_empty() {
            out.push(Sil {
                curve,
                acc,
                ranges: merged,
                turns,
                off: 0.,
            });
        }
    };
    match an {
        Analytic::Plane => {}
        Analytic::Cylinder { p, a, r } => {
            let Some(m) = a.cross(d).normalized() else {
                return;
            };
            let (t0, t1) = extent(parts, p, a);
            if !(t1 > t0) {
                return;
            }
            for side in [1., -1.] {
                let base = p + m * (r * side);
                push(
                    C3::Line {
                        a: base + a * t0,
                        b: base + a * t1,
                    },
                    CurveAccuracy::Analytic,
                    Vec::new(),
                );
            }
        }
        Analytic::Cone { apex, a, half } => {
            let e1 = perp(a);
            let e2 = a.cross(e1);
            let (da, d1, d2) = (d.dot(a), d.dot(e1), d.dot(e2));
            let rho = (d1 * d1 + d2 * d2).sqrt();
            if rho <= 1e-12 {
                return;
            }
            let c = det::tan(half) * da / rho;
            if c.abs() > 1. {
                return;
            }
            let phid = det::atan2(d2, d1);
            let (h0, h1) = extent(parts, apex, a);
            let (t0, t1) = (h0.max(0.) / det::cos(half), h1.max(0.) / det::cos(half));
            if !(t1 > t0) {
                return;
            }
            for sign in [1., -1.] {
                let phi = phid + sign * det::acos(c);
                let g =
                    a * det::cos(half) + (e1 * det::cos(phi) + e2 * det::sin(phi)) * det::sin(half);
                push(
                    C3::Line {
                        a: apex + g * t0,
                        b: apex + g * t1,
                    },
                    CurveAccuracy::Analytic,
                    Vec::new(),
                );
            }
        }
        Analytic::Sphere { c, r } => {
            let x = perp(d);
            let y = d.cross(x);
            push(
                C3::Arc {
                    o: c,
                    x,
                    y,
                    r: [r, r],
                    range: [0., TAU],
                },
                CurveAccuracy::Analytic,
                Vec::new(),
            );
        }
        Analytic::Torus { .. } | Analytic::Other => {
            // Several faces of one torus may each hold part of its silhouette: trace it on the
            // whole torus then, both its sheets where the tube crosses the axis (each face's own
            // chart keeps what lies on it). One face keeps its own chart (finer along a narrow strip).
            let whole = if parts.len() > 1 {
                S3::from_analytic(&an, [0., TAU], Vec3::ZERO)
            } else {
                None
            };
            let s = whole.as_ref().unwrap_or(s);
            let traced = if matches!(s, S3::Rev(_)) {
                s.rev_silhouette(d)
            } else {
                contour(s, trim, d)
                    .into_iter()
                    .map(|(curve, dev)| (curve, dev, Vec::new()))
                    .collect()
            };
            for (curve, dev, turns) in traced {
                // An exact curve: a circle, or a revolution's profile turned onto its outline.
                let acc = if dev == 0.
                    && matches!(curve, C3::Arc { .. } | C3::Line { .. } | C3::Spline { .. })
                {
                    CurveAccuracy::Analytic
                } else {
                    CurveAccuracy::Sampled {
                        max_sample_deviation_mm: dev,
                    }
                };
                push(curve, acc, turns);
            }
        }
    }
}

/// How far a face's surface may lie from the surface its silhouette set is traced on: rounding,
/// 1e-13 of the face's boundary size plus its coordinates (faces join a set when their
/// recognised surfaces agree to 1e-13). Only that close does a ray along the set's silhouette
/// leave the face within the own-face margin (1e-6 of the size): a surface `e` away is crossed
/// about `sqrt(2 R e)` along the ray.
pub(crate) fn join_tol(trim: &Trim) -> f64 {
    1e-13 * (1. + (trim.hi - trim.lo).len()) + 1e-15 * trim.lo.len().max(trim.hi.len())
}

/// Parameter ranges of `c` whose points are inside the face, transitions found by bisection.
/// `slack` is how far the curve itself may stand off the surface (a traced curve's chords).
pub(crate) fn inside_ranges(c: &C3, s: &S3, trim: &Trim, slack: f64) -> Vec<[f64; 2]> {
    let [t0, t1] = c.domain();
    let n = 256;
    let mut hint = None;
    // The face is closed: a silhouette along its boundary (a seam between two faces of one
    // surface, which is not drawn as an edge) is inside. Off the patch is outside: the inversion
    // clamps to the chart's domain.
    let tol = 2. * trim.chord_error + 1e-9 * (1. + (trim.hi - trim.lo).len());
    let on_patch = tol + 2. * join_tol(trim) + 2. * slack;
    let state = |t: f64, hint: &mut Option<[f64; 2]>| -> bool {
        let p = c.at(t);
        let uv = s.inverse(p, *hint);
        *hint = uv;
        let Some(uv) = uv else { return false };
        match trim.contains(uv) {
            _ if s.point(uv).dist(p) > on_patch => false,
            Some(true) => true,
            Some(false) => trim.near(p, tol),
            None => false,
        }
    };
    // Uniform samples, plus the parameters nearest to the face's boundary points: an in-face
    // interval is bounded by boundary crossings, so a narrow one between two uniform samples
    // still gets samples on both of its sides.
    let mut ts: Vec<f64> = (0..=n)
        .map(|i| t0 + (t1 - t0) * i as f64 / n as f64)
        .collect();
    let near = 0.02 * (trim.hi - trim.lo).len();
    let closest = Closest::new(c);
    ts.extend(
        trim.chord_starts()
            .iter()
            .step_by(4)
            .filter_map(|q| closest.param(*q).filter(|t| c.at(*t).dist(*q) <= near)),
    );
    ts.retain(|t| *t >= t0 && *t <= t1);
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * (t1 - t0));
    let mut hints = Vec::new();
    let states: Vec<bool> = ts
        .iter()
        .map(|t| {
            let st = state(*t, &mut hint);
            hints.push(hint);
            st
        })
        .collect();
    let mut out = Vec::new();
    let mut start: Option<f64> = None;
    for i in 0..ts.len() {
        let (Some(&t), Some(&inside)) = (ts.get(i), states.get(i)) else {
            continue;
        };
        let prev = i.checked_sub(1).and_then(|j| states.get(j).copied());
        if prev.is_some_and(|p| p != inside) {
            let (mut lo, mut hi) = (ts.get(i - 1).copied().unwrap_or(t), t);
            let near = hints.get(i).copied().flatten();
            for _ in 0..50 {
                let mid = 0.5 * (lo + hi);
                let mut h = near;
                if state(mid, &mut h) == inside {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let edge = 0.5 * (lo + hi);
            if inside {
                start = Some(edge);
            } else if let Some(s0) = start.take() {
                out.push([s0, edge]);
            }
        } else if i == 0 && inside {
            start = Some(t);
        }
    }
    if let Some(s0) = start {
        out.push([s0, t1]);
    }
    out.retain(|r| r[1] - r[0] > 1e-12 * (t1 - t0));
    out
}

/// The parameter of the point of `c` nearest to `p` (lines and arcs exactly, polylines at a
/// vertex), when `p` projects inside the curve's domain.
/// Chords of a polyline per block of [`Closest`].
const BLOCK: usize = 16;
/// Blocks per group of [`Closest`].
const GROUP: usize = 16;

/// [`closest_param`] for many points on one curve, with the same answers: a polyline's chords
/// are boxed in blocks of [`BLOCK`] and the blocks in groups of [`GROUP`]. The block nearest the
/// point is looked at first, and then every block or group whose box lies further from the point
/// than the nearest chord found so far is passed over (none of its chords can be nearer). Of
/// chords equally near, the first is kept, as [`closest_param`] keeps it.
pub(crate) struct Closest<'c> {
    c: &'c C3,
    /// Each block's first chord and its box, padded for rounding; empty for any other curve
    /// and for a polyline with a point that is not finite.
    blocks: Vec<(usize, Vec3, Vec3)>,
    /// Each group's box.
    groups: Vec<(Vec3, Vec3)>,
}

/// The box `a` grown to hold `b`.
fn grown(a: Option<&mut (Vec3, Vec3)>, b: (Vec3, Vec3)) -> Option<(Vec3, Vec3)> {
    match a {
        Some(a) => {
            *a = (a.0.min(b.0), a.1.max(b.1));
            None
        }
        None => Some(b),
    }
}

impl<'c> Closest<'c> {
    pub(crate) fn new(c: &'c C3) -> Closest<'c> {
        let mut blocks: Vec<(usize, Vec3, Vec3)> = Vec::new();
        let mut groups: Vec<(Vec3, Vec3)> = Vec::new();
        if let C3::Polyline(pts) = c {
            if pts.iter().all(|p| p.is_finite()) {
                for (i, w) in pts.windows(2).enumerate() {
                    let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                        continue;
                    };
                    let (lo, hi) = (a.min(*b), a.max(*b));
                    match blocks.last_mut() {
                        Some(last) if i % BLOCK != 0 => {
                            last.1 = last.1.min(lo);
                            last.2 = last.2.max(hi);
                        }
                        _ => blocks.push((i, lo, hi)),
                    }
                }
                // A chord's nearest point is computed with rounding: it may sit a hair outside
                // the box of its ends.
                for (_, lo, hi) in &mut blocks {
                    let big = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
                    let pad = 1e-9 * (1. + big(*lo).max(big(*hi)));
                    *lo -= Vec3::new(pad, pad, pad);
                    *hi += Vec3::new(pad, pad, pad);
                }
                for (k, (_, lo, hi)) in blocks.iter().enumerate() {
                    let last = if k % GROUP == 0 {
                        None
                    } else {
                        groups.last_mut()
                    };
                    if let Some(new) = grown(last, (*lo, *hi)) {
                        groups.push(new);
                    }
                }
            }
        }
        Closest { c, blocks, groups }
    }

    /// [`closest_param`] of `p`.
    pub(crate) fn param(&self, p: Vec3) -> Option<f64> {
        let C3::Polyline(pts) = self.c else {
            return closest_param(self.c, p);
        };
        if self.blocks.is_empty() || !p.is_finite() {
            return closest_param(self.c, p);
        }
        // The nearest chord so far: its index, parameter and distance.
        let mut best: Option<(usize, f64, f64)> = None;
        let scan = |k: usize, best: &mut Option<(usize, f64, f64)>| {
            let Some((start, _, _)) = self.blocks.get(k) else {
                return;
            };
            let end = start.saturating_add(BLOCK + 1).min(pts.len());
            let Some(run) = pts.get(*start..end) else {
                return;
            };
            for (j, w) in run.windows(2).enumerate() {
                let i = *start + j;
                let Some((t, d)) = chord_param(i, w, p) else {
                    continue;
                };
                if best.is_none_or(|(bi, _, bd)| d.total_cmp(&bd).then(i.cmp(&bi)).is_lt()) {
                    *best = Some((i, t, d));
                }
            }
        };
        let far = |lo: Vec3, hi: Vec3, best: &Option<(usize, f64, f64)>| {
            best.is_some_and(|(_, _, d)| box_dist(p, lo, hi) > d)
        };
        let blocks_of = |g: usize| {
            let first = g.saturating_mul(GROUP);
            first..first.saturating_add(GROUP).min(self.blocks.len())
        };
        // A near chord first, so that most boxes are passed over.
        let nearest = |range: std::ops::Range<usize>,
                       boxes: &dyn Fn(usize) -> Option<(Vec3, Vec3)>| {
            range
                .filter_map(|k| boxes(k).map(|(lo, hi)| (box_dist(p, lo, hi), k)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, k)| k)
        };
        let group_box = |g: usize| self.groups.get(g).copied();
        let block_box = |k: usize| self.blocks.get(k).map(|(_, lo, hi)| (*lo, *hi));
        if let Some(g) = nearest(0..self.groups.len(), &group_box) {
            if let Some(k) = nearest(blocks_of(g), &block_box) {
                scan(k, &mut best);
            }
        }
        for (g, (glo, ghi)) in self.groups.iter().enumerate() {
            if far(*glo, *ghi, &best) {
                continue;
            }
            for k in blocks_of(g) {
                let Some((lo, hi)) = block_box(k) else {
                    continue;
                };
                if !far(lo, hi, &best) {
                    scan(k, &mut best);
                }
            }
        }
        best.map(|(_, t, _)| t)
    }
}

/// How far `p` is from the box `lo`..`hi`.
fn box_dist(p: Vec3, lo: Vec3, hi: Vec3) -> f64 {
    let gap = |v: f64, a: f64, b: f64| (a - v).max(v - b).max(0.);
    Vec3::new(
        gap(p.x, lo.x, hi.x),
        gap(p.y, lo.y, hi.y),
        gap(p.z, lo.z, hi.z),
    )
    .len()
}

/// The parameter of the point of chord `i` (its ends `w`) nearest `p`, and how far it is.
fn chord_param(i: usize, w: &[Vec3], p: Vec3) -> Option<(f64, f64)> {
    let (a, b) = (*w.first()?, *w.get(1)?);
    let e = b - a;
    let f = if e.len2() > 0. {
        ((p - a).dot(e) / e.len2()).clamp(0., 1.)
    } else {
        0.
    };
    Some((i as f64 + f, (a + e * f).dist(p)))
}

pub(crate) fn closest_param(c: &C3, p: Vec3) -> Option<f64> {
    match c {
        C3::Line { a, b } => {
            let e = *b - *a;
            let l2 = e.len2();
            (l2 > 0.).then(|| ((p - *a).dot(e) / l2).clamp(0., 1.))
        }
        C3::Arc { o, x, y, r, range } => {
            let w = p - *o;
            let t = det::atan2(w.dot(*y) / r[1], w.dot(*x) / r[0]);
            // The turn of t that falls in the range, if any.
            let k = ((range[0] - t) / TAU).ceil();
            let t = t + k * TAU;
            (t <= range[1]).then_some(t)
        }
        // The nearest point on any chord, not just the nearest vertex: a face narrower than
        // the chords still gets parameters inside it.
        C3::Polyline(pts) => pts
            .windows(2)
            .enumerate()
            .filter_map(|(i, w)| chord_param(i, w, p))
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(t, _)| t),
        C3::Spline { .. } => None,
    }
}

/// Cells a side of the grid a spline face is contoured on.
const GRID: usize = 128;

/// A spline face's outline is its border where `normal . d` there is no larger than this part of
/// its value a grid cell inside: the outline is then less than that part of a cell away, by a face
/// that runs along `d` there. A round that ends tangent to a wall is so where the wall is seen
/// along itself: its normal is square to `d` all along that edge, to the 1e-6 it was fitted to.
const ON_BORDER: f64 = 1e-2;

/// Whether the outline is on the border between a border point, whose `normal . d` is `own`, and
/// one a cell inside.
fn on_border(own: f64, inside: f64) -> bool {
    own.abs() <= ON_BORDER * inside.abs()
}

/// Counts each border point of the grid of `g` cells a side that has the outline on it
/// ([`on_border`]) as on the side of zero of the point inside it, so that no curve is traced along
/// the border through the rounding there. The outline is the face's edge, which [`outline_on_edge`]
/// gives. Where the face has no edge beside the border (`has_edge`), a trimmed face's outline may
/// run there, and the point keeps its side.
fn settle_border(vals: &mut [f64], g: usize, has_edge: &dyn Fn(usize, usize) -> bool) {
    let at = |i: usize, j: usize| j * (g + 1) + i;
    let inward = |i: usize| i.clamp(1, g - 1);
    let border = (0..=g).flat_map(|k| [(k, 0), (k, g), (0, k), (g, k)]);
    let settled: Vec<(usize, f64)> = border
        .filter_map(|(i, j)| {
            let own = *vals.get(at(i, j))?;
            // At a corner the neighbours along either side may be on the outline too.
            let inside = [(inward(i), j), (i, inward(j)), (inward(i), inward(j))]
                .into_iter()
                .filter_map(|(i, j)| vals.get(at(i, j)).copied())
                .filter(|v| v.is_finite())
                .max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
            let side = own.abs().max(f64::MIN_POSITIVE).copysign(inside);
            (on_border(own, inside) && has_edge(i, j)).then_some((at(i, j), side))
        })
        .collect();
    for (k, v) in settled {
        if let Some(x) = vals.get_mut(k) {
            *x = v;
        }
    }
}

/// The face's chart box: its trim's, within the surface's domain.
fn chart_box(s: &S3, trim: &Trim) -> Option<([f64; 2], [f64; 2])> {
    let (lo, hi) = trim.uv_bounds()?;
    let dom = s.domain();
    let lo = [lo[0].max(dom[0][0]), lo[1].max(dom[1][0])];
    let hi = [hi[0].min(dom[0][1]), hi[1].min(dom[1][1])];
    (hi[0] > lo[0] && hi[1] > lo[1]).then_some((lo, hi))
}

/// The parameter ranges of the edge `c` of the spline face `s`, along the border of its chart, that
/// are the face's outline seen along `d` ([`on_border`]), and how far the edge lies from the face
/// at most where it was looked at.
/// Where the face closes on itself at the edge they are the outline only if the face turns from
/// facing along `d` to facing against it there. Where another face goes on from it, `beyond`, they
/// are not if that one faces as this one does: the two only level out along `d` and go on.
pub(crate) fn outline_on_edge(
    c: &C3,
    s: &S3,
    trim: &Trim,
    beyond: Option<(&S3, &Trim)>,
    d: Vec3,
) -> (Vec<[f64; 2]>, f64) {
    let Some((lo, hi)) = chart_box(s, trim) else {
        return (Vec::new(), 0.);
    };
    let span = [hi[0] - lo[0], hi[1] - lo[1]];
    let [t0, t1] = c.domain();
    let at = |i: usize| t0 + (t1 - t0) * i as f64 / GRID as f64;
    // The side of the chart the edge runs along, to the part of a cell the outline may be from it:
    // the direction across it and whether it is the end.
    let near = ON_BORDER / GRID as f64;
    let on_side = |uv: [f64; 2], (k, end): (usize, bool)| {
        let side = vec::at(if end { hi } else { lo }, k);
        (vec::at(uv, k) - side).abs() <= near * vec::at(span, k)
    };
    let sides = [(0, false), (0, true), (1, false), (1, true)];
    let middle = s.inverse(c.at(0.5 * (t0 + t1)), None);
    let Some((k, end)) = middle.and_then(|uv| sides.into_iter().find(|side| on_side(uv, *side)))
    else {
        return (Vec::new(), 0.);
    };
    let f = |p: [f64; 2]| s.normal(p).map_or(f64::NAN, |n| n.dot(d));
    // On the side `end` of the chart at `uv`: `normal . d` a cell inside, if the outline is there.
    let facing = |mut uv: [f64; 2], end: bool| {
        let (side, cell) = if end { (hi, -1.) } else { (lo, 1.) };
        vec::set(&mut uv, k, vec::at(side, k));
        let own = f(uv);
        vec::set(
            &mut uv,
            k,
            vec::at(side, k) + cell * vec::at(span, k) / GRID as f64,
        );
        let inside = f(uv);
        on_border(own, inside).then_some(inside)
    };
    // The point across the chart, on its other side: the edge's own point where the face closes on
    // itself there. A face that narrows to nothing towards the edge's end only comes near it.
    let across = |mut uv: [f64; 2]| {
        vec::set(&mut uv, k, vec::at(if end { lo } else { hi }, k));
        uv
    };
    let slack = 2. * trim.chord_error + 1e-6 * (1. + (trim.hi - trim.lo).len());
    let closed = [0.25, 0.5, 0.75].iter().all(|x| {
        let p = c.at(t0 + (t1 - t0) * x);
        s.inverse(p, None)
            .is_some_and(|uv| s.point(across(uv)).dist(p) <= slack)
    });
    // A grid cell of the face beyond: its bounds are as long to find as its boundary.
    let cell_beyond = std::cell::LazyCell::new(|| {
        let (lo, hi) = beyond?.1.uv_bounds()?;
        Some([hi[0] - lo[0], hi[1] - lo[1]].map(|side| side / GRID as f64))
    });
    let off = std::cell::Cell::new(0f64);
    let is_outline = |t: f64| {
        let p = c.at(t);
        let Some(uv) = s.inverse(p, None) else {
            return false;
        };
        let gap = s.point(uv).dist(p);
        let Some(here) = facing(uv, end).filter(|_| on_side(uv, (k, end))) else {
            return false;
        };
        let turns = || facing(across(uv), !end).is_some_and(|there| (there > 0.) != (here > 0.));
        let goes_on = || {
            let beside =
                |((next, trim), cell)| facing_beside(next, trim, cell, p, s.normal(uv)?, d);
            beyond
                .zip(*cell_beyond)
                .and_then(beside)
                .is_some_and(|there| (there > 0.) == (here > 0.) && !on_border(there, here))
        };
        let outline = if closed { turns() } else { !goes_on() };
        if outline {
            off.set(off.get().max(gap));
        }
        outline
    };
    let on: Vec<bool> = (0..=GRID).map(|i| is_outline(at(i))).collect();
    let change = |inside: usize, outside: usize| {
        let (mut a, mut b) = (at(inside), at(outside));
        for _ in 0..40 {
            let m = 0.5 * (a + b);
            if is_outline(m) {
                a = m;
            } else {
                b = m;
            }
        }
        a
    };
    let mut out = Vec::new();
    let mut from = None;
    for i in 0..=GRID {
        if on.get(i) != Some(&true) {
            continue;
        }
        let first = *from.get_or_insert(i);
        if on.get(i + 1) == Some(&true) {
            continue;
        }
        from = None;
        // An outline that only crosses the edge is on it at one sample at most. One that comes to
        // the sample beside the edge's end goes on to the end: the point a cell inside the end lies
        // on another side of the chart, which may be an outline too.
        if i > first {
            let a = match first {
                0 | 1 => t0,
                _ => change(first, first - 1),
            };
            let b = if i + 1 >= GRID { t1 } else { change(i, i + 1) };
            out.push([a, b]);
        }
    }
    (out, off.get())
}

/// `normal . d` of the face `s` a grid cell (`cell` its sides) inside it from the point `p` of its
/// boundary, the normal on the side of `own`, that of a face it goes on from smoothly there: the
/// largest across and along the chart. `None` where the two meet at an angle or the face is narrower
/// than that at `p`.
fn facing_beside(s: &S3, trim: &Trim, cell: [f64; 2], p: Vec3, own: Vec3, d: Vec3) -> Option<f64> {
    let uv = s.inverse(p, None)?;
    let same = s.normal(uv)?.dot(own);
    if same.abs() < 0.99 {
        return None;
    }
    [(0, 1.), (0, -1.), (1, 1.), (1, -1.)]
        .into_iter()
        .filter_map(|(k, way)| {
            let mut q = uv;
            vec::set(&mut q, k, vec::at(uv, k) + way * vec::at(cell, k));
            (trim.contains(q) == Some(true)).then(|| s.normal(q).map(|n| n.dot(d)))?
        })
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|facing| facing * same.signum())
}

/// Zero set of `normal . d` on a chart grid over the face's chart box.
fn contour(s: &S3, trim: &Trim, d: Vec3) -> Vec<(C3, f64)> {
    let Some((lo, hi)) = chart_box(s, trim) else {
        return Vec::new();
    };
    let g = GRID;
    let uv = |i: usize, j: usize| {
        [
            lo[0] + (hi[0] - lo[0]) * i as f64 / g as f64,
            lo[1] + (hi[1] - lo[1]) * j as f64 / g as f64,
        ]
    };
    let f = |p: [f64; 2]| s.normal(p).map_or(f64::NAN, |n| n.dot(d));
    let mut vals: Vec<f64> = (0..=g)
        .flat_map(|j| (0..=g).map(move |i| (i, j)))
        .map(|(i, j)| f(uv(i, j)))
        .collect();
    // Whether an edge passes within a cell of the border point (i, j): one that is not straight in
    // the chart leaves the border by a part of a cell and comes back, along rounding all the way.
    let slack = 2. * trim.chord_error + 1e-9 * (1. + (trim.hi - trim.lo).len());
    let has_edge = |i: usize, j: usize| {
        let p = s.point(uv(i, j));
        let cell = p.dist(s.point(uv(i.clamp(1, g - 1), j.clamp(1, g - 1))));
        trim.near(p, slack + cell)
    };
    settle_border(&mut vals, g, &has_edge);
    let val = |i: usize, j: usize| vals.get(j * (g + 1) + i).copied().unwrap_or(f64::NAN);
    let zero = |a: [f64; 2], b: [f64; 2], fa: f64| -> [f64; 2] {
        let (mut lo, mut hi, mut flo) = (a, b, fa);
        for _ in 0..50 {
            let m = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
            let fm = f(m);
            if fm.is_nan() {
                break;
            }
            if (fm > 0.) == (flo > 0.) {
                lo = m;
                flo = fm;
            } else {
                hi = m;
            }
        }
        [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])]
    };
    // Edge ids: horizontal (i,j)-(i+1,j) = 2k, vertical (i,j)-(i,j+1) = 2k+1, k = j*(g+1)+i.
    let mut points = std::collections::BTreeMap::new();
    let mut crossing = |id: usize, a: (usize, usize), b: (usize, usize)| -> Option<usize> {
        let (fa, fb) = (val(a.0, a.1), val(b.0, b.1));
        if fa.is_nan() || fb.is_nan() || (fa > 0.) == (fb > 0.) {
            return None;
        }
        points
            .entry(id)
            .or_insert_with(|| zero(uv(a.0, a.1), uv(b.0, b.1), fa));
        Some(id)
    };
    let mut links: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for j in 0..g {
        for i in 0..g {
            let k = |i: usize, j: usize| j * (g + 1) + i;
            let e = [
                crossing(2 * k(i, j), (i, j), (i + 1, j)),
                crossing(2 * k(i + 1, j) + 1, (i + 1, j), (i + 1, j + 1)),
                crossing(2 * k(i, j + 1), (i, j + 1), (i + 1, j + 1)),
                crossing(2 * k(i, j) + 1, (i, j), (i, j + 1)),
            ];
            let found: Vec<usize> = e.iter().flatten().copied().collect();
            let pairs: Vec<(usize, usize)> = match found.as_slice() {
                [a, b] => vec![(*a, *b)],
                [a, b, c, dd] => {
                    let centre = f([
                        0.5 * (uv(i, j)[0] + uv(i + 1, j)[0]),
                        0.5 * (uv(i, j)[1] + uv(i, j + 1)[1]),
                    ]);
                    if (centre > 0.) == (val(i, j) > 0.) {
                        vec![(*a, *b), (*c, *dd)]
                    } else {
                        vec![(*a, *dd), (*b, *c)]
                    }
                }
                _ => Vec::new(),
            };
            for (a, b) in pairs {
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
        }
    }
    // Chain the links into polylines.
    let mut used = std::collections::BTreeSet::new();
    let mut chains = Vec::new();
    let starts: Vec<usize> = links
        .iter()
        .filter(|(_, v)| v.len() == 1)
        .map(|(k, _)| *k)
        .chain(links.keys().copied())
        .collect();
    for s0 in starts {
        if used.contains(&s0) {
            continue;
        }
        let mut chain = vec![s0];
        used.insert(s0);
        let mut cur = s0;
        while let Some(next) = links
            .get(&cur)
            .and_then(|v| v.iter().find(|n| !used.contains(*n)).copied())
        {
            used.insert(next);
            chain.push(next);
            cur = next;
        }
        // Close loops back to their start.
        if chain.len() > 2 && links.get(&cur).is_some_and(|v| v.contains(&s0)) {
            chain.push(s0);
        }
        if chain.len() >= 2 {
            chains.push(chain);
        }
    }
    let mut out = Vec::new();
    for chain in chains {
        let uvs: Vec<[f64; 2]> = chain
            .iter()
            .filter_map(|id| points.get(id).copied())
            .collect();
        let pts: Vec<Vec3> = uvs.iter().map(|p| s.point(*p)).collect();
        // Deviation: refine each chord's midpoint onto the curve across the chord.
        let mut dev = 0f64;
        for (w, q) in uvs.windows(2).zip(pts.windows(2)) {
            let (Some(a), Some(b), Some(pa), Some(pb)) = (w.first(), w.get(1), q.first(), q.get(1))
            else {
                continue;
            };
            let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let n = [-(b[1] - a[1]), b[0] - a[0]];
            let (x, y) = ([m[0] - n[0], m[1] - n[1]], [m[0] + n[0], m[1] + n[1]]);
            let (fx, fy) = (f(x), f(y));
            if fx.is_nan() || fy.is_nan() || (fx > 0.) == (fy > 0.) {
                continue;
            }
            let exact = s.point(zero(x, y, fx));
            dev = dev.max(exact.dist_to_segment(*pa, *pb));
        }
        out.push((C3::Polyline(pts), dev));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::settle_border;

    /// A grid whose zero runs beside its left border, much nearer than a hundredth of a cell: with
    /// an edge along that border it is the edge's, without one it stays to be traced.
    #[test]
    fn a_zero_beside_the_border_is_settled_only_where_an_edge_runs() {
        let g = 4;
        let vals: Vec<f64> = (0..=g)
            .flat_map(|_| (0..=g).map(|i| 1e-5 - i as f64))
            .collect();
        let crossed = |vals: &[f64]| {
            let row = |v: &[f64]| v.windows(2).filter(|w| (w[0] > 0.) != (w[1] > 0.)).count();
            vals.chunks(g + 1).map(row).sum::<usize>()
        };
        assert_eq!(crossed(&vals), g + 1);
        let settled = |has_edge: &dyn Fn(usize, usize) -> bool| {
            let mut vals = vals.clone();
            settle_border(&mut vals, g, has_edge);
            crossed(&vals)
        };
        assert_eq!(settled(&|_, _| true), 0);
        assert_eq!(settled(&|_, _| false), g + 1);
        assert_eq!(settled(&|i, j| i == 0 && j < 2), g - 1);
    }
}
