//! How the boundary of a screw sweep's section lies against its own copies moved along the axis
//! by whole pitches: the arrangement the union of the turns is built from. Pure geometry: the
//! section's curves cross each other's copies, each crossing is polished to rounding, and each
//! stretch between crossings is classed by which side of the copy its material lies.

use super::{bad, bspline_of, MAX_TURNS, OP};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::curve::spline_projection::bezier_spans;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::prism::profile::{spans_hold, H2};

/// Newton steps a crossing may take from the solver's point to rounding (the solver's point is
/// within its own tolerance, so quadratic convergence needs a few).
const NEWTON_STEPS: usize = 8;
/// The sine below which two crossing tangents are parallel: the kernel's bound for a parallel
/// tilt (`crates/kernel/src/helix.rs`). Parallel tangents are a touch, not a crossing.
const PARALLEL: f64 = 1e-9;

/// The `i`-th item; a position outside the section is an error, never a panic.
fn item<T>(items: &[T], i: usize) -> Result<&T> {
    items
        .get(i)
        .ok_or_else(|| bad("a curve index is outside the section"))
}

/// The `i`-th item, mutably; a position outside the section is an error, never a panic.
fn slot<T>(items: &mut [T], i: usize) -> Result<&mut T> {
    items
        .get_mut(i)
        .ok_or_else(|| bad("a curve index is outside the section"))
}

/// Which side of a copy's boundary a stretch of the section lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    /// Outside the copy.
    Out,
    /// Inside the copy's material.
    In,
    /// On the copy's boundary, with the material on the same side.
    Same,
    /// On the copy's boundary, with the material on opposite sides.
    Opp,
}

/// A stretch of one section curve between its crossings with the other turns.
#[derive(Clone, Debug)]
pub(super) struct Arc {
    /// The curve's index in the profile.
    pub curve: usize,
    /// The curve's parameter at the start and the end of the stretch.
    pub from: f64,
    pub to: f64,
    /// Against copy `n` at `class[n + reach]`, for `|n| <= reach`; the middle entry is unused.
    class: Vec<Class>,
}

/// The arrangement of a closed section against its copies `n` pitches along the axis, for
/// `|n| <= reach`.
#[derive(Clone, Debug)]
pub(super) struct Section {
    reach: usize,
    pitch: f64,
    tol: f64,
    arcs: Vec<Arc>,
    /// Each arc's start and end in section coordinates `(z, r)`.
    ends: Vec<[Point2; 2]>,
    /// Each arc's span in section coordinates: max of chord length and start-to-midpoint distance
    /// (so a closed arc keeps its diameter rather than zero).
    spans: Vec<f64>,
    /// Whether the section is tall enough to meet copies more turns away than the sweep makes.
    /// The cuts those copies would make are missing, so the stretches the first and last turn
    /// share at the cap half-plane may be cut at different points.
    fewer_turns: bool,
}

/// Section coordinates: `z` along the axis and `r` along `e` from the axis.
#[derive(Clone, Copy, Debug)]
struct Frame {
    o: Point3,
    axis: Vec3,
    e: Vec3,
}

impl Frame {
    fn zr(self, p: Point3) -> Point2 {
        self.zr_dir(p - self.o)
    }

    fn zr_dir(self, d: Vec3) -> Point2 {
        Point2::new(d.dot(self.axis), d.dot(self.e))
    }
}

/// The unnamed solution object of the curve solves here.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Unnamed;

impl SolutionObject for Unnamed {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Other
    }
}

/// A stretch `[lo, hi]` of `curve` lying on copy `n` of `other`; `other_lo` and `other_hi` are
/// the matching parameters of `other`.
#[derive(Clone, Copy, Debug)]
struct Coincidence {
    curve: usize,
    n: i64,
    lo: f64,
    hi: f64,
    other: usize,
    other_lo: f64,
    other_hi: f64,
}

/// A curve's control-point range along the axis and its Bézier spans in section coordinates.
fn section_form(b: &BSplineCurve, frame: Frame) -> Result<(f64, f64, Vec<Vec<H2>>)> {
    let canon = b.canonical()?;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut ctrl = Vec::new();
    for (i, p) in canon.control_points.iter().enumerate() {
        let z = frame.zr(*p);
        lo = lo.min(z.x);
        hi = hi.max(z.x);
        let w = if canon.weights.is_empty() {
            1.0
        } else {
            canon
                .weights
                .get(i)
                .copied()
                .ok_or_else(|| bad("a weight is missing for a control point"))?
        };
        ctrl.push([z.x * w, z.y * w, 0.0, w]);
    }
    let mut knots = Vec::new();
    for (&t, &m) in canon.knots.iter().zip(canon.knot_multiplicities.iter()) {
        knots.extend(std::iter::repeat_n(t, m));
    }
    let spans = bezier_spans(canon.degree, &knots, &ctrl)?
        .into_iter()
        .map(|span| span.iter().map(|s| [s[0], s[1], s[3]]).collect())
        .collect();
    Ok((lo, hi, spans))
}

/// The first derivative of `c` at `t`, in section coordinates.
fn tangent(k: &Kernel, frame: Frame, c: &Curve, t: f64) -> Result<Point2> {
    let derivs = c.evaluate(k, t, 1, false, false)?;
    let d = derivs
        .get(1)
        .copied()
        .ok_or_else(|| bad("a curve gave no tangent"))?;
    Ok(frame.zr_dir(d))
}

/// Clamps `t` to the curve's natural interval.
fn within(iv: &Extent1d, t: f64) -> f64 {
    iv.clamp_value(t)
}

/// The crossing of curve `ci` at `ti` with copy `m` pitches along the axis of curve `cj` at
/// `tj`, polished to rounding by Newton's method in section coordinates. Where the two
/// tangents are parallel the crossing is a touch and the solver's parameters are kept. A
/// parameter clamped to its curve's end whose point lies within `tol` of the other curve is the
/// end itself (the curve ends within the distance the arrangement decides crossings with); any
/// other crossing must reach rounding.
fn polish(
    k: &Kernel,
    frame: Frame,
    crossing: (&Curve, &Curve),
    natural: (&Extent1d, &Extent1d),
    shift: f64,
    params: (f64, f64),
    tol: f64,
) -> Result<(f64, f64)> {
    let (ci, cj) = crossing;
    let (ii, ij) = natural;
    let (mut ti, mut tj) = params;
    let target = Point2::new(shift, 0.0);
    let residual = |ti: f64, tj: f64| -> Result<(Point2, f64)> {
        let p = frame.zr(ci.evaluate_point(k, ti)?);
        let q = frame.zr(cj.evaluate_point(k, tj)?);
        Ok((p - q - target, p.length()))
    };
    let (ti_dir, tj_dir) = (tangent(k, frame, ci, ti)?, tangent(k, frame, cj, tj)?);
    let scale = ti_dir.length() * tj_dir.length();
    if !(scale.is_finite() && scale > 0.0) {
        return Err(bad("a section curve has no tangent at a crossing"));
    }
    let cross = ti_dir.x * tj_dir.y - ti_dir.y * tj_dir.x;
    if cross.abs() / scale < PARALLEL {
        return Ok((ti, tj));
    }
    for _ in 0..NEWTON_STEPS {
        let (f, size) = residual(ti, tj)?;
        if f.length() <= 8.0 * f64::EPSILON * (1.0 + size) {
            return Ok((ti, tj));
        }
        let di = tangent(k, frame, ci, ti)?;
        let dj = tangent(k, frame, cj, tj)?;
        // J (dti, dtj) = -f with J = [di, -dj] in the (z, r) components
        let det = di.x * (-dj.y) - (-dj.x) * di.y;
        let dti = ((-f.x) * (-dj.y) - (-dj.x) * (-f.y)) / det;
        let dtj = (di.x * (-f.y) - di.y * (-f.x)) / det;
        ti = within(ii, ti + dti);
        tj = within(ij, tj + dtj);
    }
    let (f, _) = residual(ti, tj)?;
    let at_end = |t: f64, iv: &Extent1d| t == iv.min() || t == iv.max();
    if f.length() <= tol && (at_end(ti, ii) || at_end(tj, ij)) {
        return Ok((ti, tj));
    }
    Err(bad(
        "a crossing of the section with a neighbouring turn does not converge",
    ))
}

/// The coincidence that covers `t` on copy `n` of `curve`, if any.
fn coincidence_at(list: &[Coincidence], curve: usize, n: i64, t: f64) -> Option<&Coincidence> {
    list.iter()
        .find(|c| c.curve == curve && c.n == n && c.lo <= t && t <= c.hi)
}

/// `Same` when the section's material lies on one side of a coincident stretch and its copy's on
/// the same side (the tangents point the same way), `Opp` when on opposite sides.
fn coincident_class(
    k: &Kernel,
    frame: Frame,
    curves: &[Curve],
    co: &Coincidence,
    t: f64,
) -> Result<Class> {
    if !(co.hi > co.lo) {
        return Err(bad("a coincident stretch of the section has no length"));
    }
    let s = (t - co.lo) / (co.hi - co.lo);
    let t_other = co.other_lo + s * (co.other_hi - co.other_lo);
    let a = tangent(k, frame, item(curves, co.curve)?, t)?;
    let b = tangent(k, frame, item(curves, co.other)?, t_other)?;
    let d = a.dot(b);
    if d > 0.0 {
        Ok(Class::Same)
    } else if d < 0.0 {
        Ok(Class::Opp)
    } else {
        Err(bad("a coincident stretch of the section has no direction"))
    }
}

/// A stretch's ends `(a0, a1)` on one curve, with the matching ends `(b0, b1)` on the other,
/// put in increasing order of the first curve's parameter.
fn ordered(a0: f64, a1: f64, b0: f64, b1: f64) -> (f64, f64, f64, f64) {
    if a0 <= a1 {
        (a0, a1, b0, b1)
    } else {
        (a1, a0, b1, b0)
    }
}

/// A shifted copy's position: the section's curve `c` moved `m` pitches along the axis.
fn copy_of(k: &Kernel, c: &Curve, m: f64, axis: Vec3) -> Result<Curve> {
    let mut moved = c.copy(k)?;
    let placement = Axis2Placement::new(Point3::ZERO + axis * m, Vec3::X, Vec3::Y);
    moved.transform(k, &placement, None)?;
    Ok(moved)
}

/// The arrangement of the closed section `profile` (its curves in order, in the half-plane of
/// the axis `o` `axis` through `e`) against its copies moved `pitch`, `2 pitch`, ... along the
/// axis, up to the turns the sweep makes. `None` when no copy meets the section.
///
/// # Errors
///
/// `bad` when the curves are not one closed loop in order, a crossing cannot be decided, or a
/// stretch's side is undecidable; the kernel's own errors otherwise.
#[allow(clippy::too_many_arguments)]
pub(super) fn arrange(
    k: &Kernel,
    profile: &[Curve],
    o: Point3,
    axis: Vec3,
    e: Vec3,
    pitch: f64,
    turns: f64,
    tol: f64,
) -> Result<Option<Section>> {
    if profile.is_empty() {
        return Err(bad("the section has no curves"));
    }
    if !(pitch.is_finite() && pitch != 0.0) {
        return Err(bad("the pitch is not a finite, non-zero length"));
    }
    if !(turns.is_finite() && (0.0..=MAX_TURNS).contains(&turns)) {
        return Err(bad("the turns are not a count of turns the sweep takes"));
    }
    let frame = Frame { o, axis, e };
    let bsplines = profile
        .iter()
        .map(bspline_of)
        .collect::<Result<Vec<BSplineCurve>>>()?;
    let curves: Vec<Curve> = bsplines.iter().cloned().map(Curve::from).collect();
    let forms = bsplines
        .iter()
        .map(|b| section_form(b, frame))
        .collect::<Result<Vec<_>>>()?;
    let (lo, hi) = forms
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), f| {
            (l.min(f.0), h.max(f.1))
        });
    let by_height = ((hi - lo + tol) / pitch.abs()).floor();
    let by_pitch = by_height.min(turns.floor());
    if !(by_pitch >= 1.0) {
        return Ok(None);
    }
    let jmax = by_pitch as usize;

    let n = curves.len();
    let ivs: Vec<Extent1d> = curves.iter().map(Curve::natural_interval).collect();
    for i in 0..n {
        let next = if i + 1 == n { 0 } else { i + 1 };
        let end = item(&curves, i)?.evaluate_point(k, item(&ivs, i)?.max())?;
        let start = item(&curves, next)?.evaluate_point(k, item(&ivs, next)?.min())?;
        if (end - start).length() > tol {
            return Err(bad(
                "the turns meet and the profile is not one closed loop of curves in order",
            ));
        }
    }

    let mut params: Vec<Vec<f64>> = vec![Vec::new(); n];
    let mut coincident: Vec<Coincidence> = Vec::new();
    let mut reach = 0usize;
    for m in 1..=jmax {
        k.check_cancelled(OP)?;
        let shift = m as f64 * pitch;
        for j in 0..n {
            let moved = copy_of(k, item(&curves, j)?, shift, axis)?;
            for i in 0..n {
                let sols = item(&curves, i)?.global_curve_intersect::<Unnamed>(
                    k,
                    item(&ivs, i)?,
                    &moved,
                    item(&ivs, j)?,
                    tol,
                    &CurveIntersectOptions::default(),
                )?;
                for sol in sols.as_slice() {
                    match sol.solution_type {
                        SolutionType::SingleValue => {
                            let (ti, tj) = polish(
                                k,
                                frame,
                                (item(&curves, i)?, item(&curves, j)?),
                                (item(&ivs, i)?, item(&ivs, j)?),
                                shift,
                                (sol.start.param(0)?, sol.start.param(1)?),
                                tol,
                            )?;
                            slot(&mut params, i)?.push(ti);
                            slot(&mut params, j)?.push(tj);
                            reach = reach.max(m);
                        }
                        SolutionType::RangeOfValues => {
                            let (a0, a1) = (sol.start.param(0)?, sol.end.param(0)?);
                            let (b0, b1) = (sol.start.param(1)?, sol.end.param(1)?);
                            slot(&mut params, i)?.extend([a0, a1]);
                            slot(&mut params, j)?.extend([b0, b1]);
                            reach = reach.max(m);
                            let n_m = m as i64;
                            // each curve's stretch in its own increasing order, its ends matched
                            let (ilo, ihi, jlo, jhi) = ordered(a0, a1, b0, b1);
                            coincident.push(Coincidence {
                                curve: i,
                                n: n_m,
                                lo: ilo,
                                hi: ihi,
                                other: j,
                                other_lo: jlo,
                                other_hi: jhi,
                            });
                            let (jlo, jhi, ilo, ihi) = ordered(b0, b1, a0, a1);
                            coincident.push(Coincidence {
                                curve: j,
                                n: -n_m,
                                lo: jlo,
                                hi: jhi,
                                other: i,
                                other_lo: ilo,
                                other_hi: ihi,
                            });
                        }
                        _ => {
                            return Err(bad(
                                "the section's turns meet in a form the arrangement cannot decide",
                            ))
                        }
                    }
                }
            }
        }
    }
    if reach == 0 {
        return Ok(None);
    }

    // The arcs: each curve cut at its crossings, a cut that lies within `tol` of the one before
    // (or of the curve's end) is the same point.
    let mut raw: Vec<(usize, f64, f64)> = Vec::new();
    for i in 0..n {
        let (start, end) = (item(&ivs, i)?.min(), item(&ivs, i)?.max());
        let end_pt = item(&curves, i)?.evaluate_point(k, end)?;
        let mut ts = std::mem::take(slot(&mut params, i)?);
        ts.sort_by(f64::total_cmp);
        let mut cuts = vec![start];
        let mut last = (start, item(&curves, i)?.evaluate_point(k, start)?);
        for t in ts {
            if t <= start || t >= end {
                continue;
            }
            let p = item(&curves, i)?.evaluate_point(k, t)?;
            if (p - last.1).length() > tol && (p - end_pt).length() > tol {
                cuts.push(t);
                last = (t, p);
            }
        }
        cuts.push(end);
        raw.extend(cuts.windows(2).filter_map(|w| match *w {
            [a, b] => Some((i, a, b)),
            _ => None,
        }));
    }

    let forms_spans: Vec<Vec<Vec<H2>>> = forms.into_iter().map(|f| f.2).collect();
    let loop_spans: Vec<Vec<H2>> = forms_spans.into_iter().flatten().collect();
    let reach_i = reach as i64;
    let mut arcs = Vec::new();
    let mut ends = Vec::new();
    let mut spans = Vec::new();
    for (curve, from, to) in raw {
        let mid = 0.5 * (from + to);
        let mid_pt = frame.zr(item(&curves, curve)?.evaluate_point(k, mid)?);
        let mut class = vec![Class::Out; 2 * reach + 1];
        for (s, slot) in class.iter_mut().enumerate() {
            let shift_n = s as i64 - reach_i;
            if shift_n == 0 {
                continue;
            }
            *slot = if let Some(co) = coincidence_at(&coincident, curve, shift_n, mid) {
                coincident_class(k, frame, &curves, co, mid)?
            } else {
                let probe = Point2::new(mid_pt.x - shift_n as f64 * pitch, mid_pt.y);
                match spans_hold(&loop_spans, probe) {
                    Some(true) => Class::In,
                    Some(false) => Class::Out,
                    None => {
                        return Err(bad(
                            "the turns meet too closely to tell where: the section's own boundary and a neighbouring turn's nearly coincide",
                        ))
                    }
                }
            };
        }
        arcs.push(Arc {
            curve,
            from,
            to,
            class,
        });
        let p0 = frame.zr(item(&curves, curve)?.evaluate_point(k, from)?);
        let p1 = frame.zr(item(&curves, curve)?.evaluate_point(k, to)?);
        spans.push((p1 - p0).length().max((mid_pt - p0).length()));
        ends.push([p0, p1]);
    }
    Ok(Some(Section {
        reach,
        pitch,
        tol,
        arcs,
        ends,
        spans,
        fewer_turns: by_height > turns.floor(),
    }))
}

impl Section {
    /// The most turns the section meets: the copies `|n| <= reach` that touch it.
    #[cfg(test)]
    pub(super) fn reach(&self) -> usize {
        self.reach
    }

    /// The arcs, in order along each curve, curves in profile order.
    pub(super) fn arcs(&self) -> &[Arc] {
        &self.arcs
    }

    /// The class of arc `arc` against copy `n`: `Out` for `n == 0` and for copies beyond the
    /// reach.
    pub(super) fn class(&self, arc: usize, n: i64) -> Result<Class> {
        let a = self
            .arcs
            .get(arc)
            .ok_or_else(|| bad("an arc index is outside the section"))?;
        let reach =
            i64::try_from(self.reach).map_err(|_| bad("the section's reach is too large"))?;
        if n == 0 || n.unsigned_abs() > self.reach as u64 {
            return Ok(Class::Out);
        }
        let slot = usize::try_from(n + reach).map_err(|_| bad("a copy index is out of range"))?;
        a.class
            .get(slot)
            .copied()
            .ok_or_else(|| bad("an arc has no class for a copy in reach"))
    }

    /// Whether arc `arc` is part of the union's boundary with `earlier` whole turns before it
    /// and `later` after it: against each copy in those turns it is `Out`, or `Same` for a
    /// later copy (the earlier sheet owns a shared stretch).
    pub(super) fn exposed(&self, arc: usize, earlier: usize, later: usize) -> Result<bool> {
        let before = earlier.min(self.reach) as i64;
        let after = later.min(self.reach) as i64;
        for n in -before..=after {
            if n == 0 {
                continue;
            }
            let ok = match self.class(arc, n)? {
                Class::Out => true,
                Class::Same => n > 0,
                Class::In | Class::Opp => false,
            };
            if !ok {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A cap's boundary: the arcs of the section's own sheet (`(a, 0)`) and of the copies
    /// `1..=count` (`start`) or `-1..=-count` (`!start`) that bound the union at that end.
    pub(super) fn cap(&self, start: bool, count: usize) -> Result<Vec<(usize, i64)>> {
        let c = count.min(self.reach) as i64;
        let s: i64 = if start { 1 } else { -1 };
        let mut out = Vec::new();
        for a in 0..self.arcs.len() {
            let mut own = true;
            for m in 1..=c {
                if !matches!(self.class(a, s * m)?, Class::Out | Class::Opp) {
                    own = false;
                    break;
                }
            }
            if own {
                out.push((a, 0));
            }
            for m in 1..=c {
                if self.class(a, -s * m)? != Class::In {
                    continue;
                }
                let mut bounds = true;
                for m2 in 1..=c {
                    if m2 == m {
                        continue;
                    }
                    let nn = s * (m2 - m);
                    let ok = match self.class(a, nn)? {
                        Class::Out => true,
                        Class::Same => nn > 0,
                        Class::In | Class::Opp => false,
                    };
                    if !ok {
                        bounds = false;
                        break;
                    }
                }
                if bounds {
                    out.push((a, s * m));
                }
            }
        }
        Ok(out)
    }

    /// Whether the stitch has to split edges at vertices: the sweep makes fewer turns than the
    /// section's height spans, so two walls on one stretch may end at different points.
    pub(super) fn needs_edge_splits(&self) -> bool {
        self.fewer_turns
    }

    /// The shortest span among the section's arcs in `(z, r)` space.
    pub(super) fn min_arc_span(&self) -> f64 {
        self.spans.iter().copied().fold(f64::INFINITY, f64::min)
    }

    /// Whether the turns, with `earlier` before and `later` after the section, meet only where
    /// two arcs meet: every point where arcs of the sheets meet has 0 or 2 exposed arcs. A
    /// point where 4 exposed arcs meet is turns touching along a line, not a solid.
    pub(super) fn closes(&self, earlier: usize, later: usize) -> Result<()> {
        let before = i64::try_from(earlier).map_err(|_| bad("the turns are too many"))?;
        let after = i64::try_from(later).map_err(|_| bad("the turns are too many"))?;
        for ends in &self.ends {
            for end in ends {
                for m in -before..=after {
                    let count = self.count_at(*end, m, earlier, later)?;
                    if count != 0 && count != 2 {
                        return Err(bad(
                            "neighbouring turns touch along a line without overlapping: the result would not be a solid",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The exposed arcs with an end at `base` shifted by `base_sheet` pitches, each (arc, sheet)
    /// pair counted once. Computing the relative shift `dm = sheet - base_sheet` avoids
    /// `base_sheet * pitch` cancellation across turns near the tolerance boundary.
    fn count_at(
        &self,
        base: Point2,
        base_sheet: i64,
        earlier: usize,
        later: usize,
    ) -> Result<usize> {
        let before = i64::try_from(earlier).map_err(|_| bad("the turns are too many"))?;
        let after = i64::try_from(later).map_err(|_| bad("the turns are too many"))?;
        let mut count = 0;
        for (a, ends) in self.ends.iter().enumerate() {
            // the sheets on which this arc has an end at `v`: one arc may meet `v` on two sheets
            let mut sheets: Vec<i64> = Vec::new();
            for end in ends {
                let dm = ((base.x - end.x) / self.pitch).round();
                let diff = Point2::new((end.x - base.x) + dm * self.pitch, end.y - base.y);
                if diff.length() > self.tol {
                    continue;
                }
                let sheet = base_sheet + dm as i64;
                if sheet >= -before && sheet <= after && !sheets.contains(&sheet) {
                    sheets.push(sheet);
                }
            }
            for sheet in sheets {
                let before_m = usize::try_from(before + sheet)
                    .map_err(|_| bad("a turn index is out of range"))?;
                let after_m = usize::try_from(after - sheet)
                    .map_err(|_| bad("a turn index is out of range"))?;
                if self.exposed(a, before_m, after_m)? {
                    count += 1;
                }
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
    use crate::primitive::api_curves::create_line_segment;
    use Class::{In, Opp, Out, Same};

    /// Corners `(z, r)` of a polygon section in the XZ plane about Z, its sides in order.
    fn polygon(zr: &[(f64, f64)]) -> Vec<Curve> {
        zr.iter()
            .zip(zr.iter().cycle().skip(1))
            .map(|(&(az, ar), &(bz, br))| {
                Curve::from(
                    create_line_segment(Point3::new(ar, 0.0, az), Point3::new(br, 0.0, bz))
                        .unwrap(),
                )
            })
            .collect()
    }

    /// A circle of `radius` centred at `(z, r)` in the XZ plane.
    fn round(z: f64, r: f64, radius: f64) -> Vec<Curve> {
        let frame = Axis2Placement::new(Point3::new(r, 0.0, z), Vec3::X, Vec3::Z);
        let c = BSplineCurve::create_circle_segment(
            3,
            &frame,
            radius,
            0.0,
            360.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        vec![Curve::from(c)]
    }

    fn arrange_on(profile: &[Curve], pitch: f64, turns: f64) -> Result<Option<Section>> {
        arrange(
            &Kernel::default(),
            profile,
            Point3::ZERO,
            Vec3::Z,
            Vec3::X,
            pitch,
            turns,
            1e-6,
        )
    }

    /// The arc's start and end as fractions of its curve's natural interval.
    fn fractions(profile: &[Curve], arc: &Arc) -> (f64, f64) {
        let iv = bspline_of(&profile[arc.curve]).unwrap().natural_interval();
        let span = iv.max() - iv.min();
        ((arc.from - iv.min()) / span, (arc.to - iv.min()) / span)
    }

    #[test]
    fn the_issues_trapezoid_is_arranged_against_its_neighbours() {
        let r_star = 3.4 / 0.55;
        let t_star = (8.0 - r_star) / 2.0;
        let profile = polygon(&[(-1.3, 8.0), (-0.7, 8.0), (-0.15, 6.0), (-1.85, 6.0)]);
        let section = arrange_on(&profile, 1.6, 8.0).unwrap().unwrap();
        assert_eq!(section.reach(), 1);
        // curve, arc as fractions of its line, class against +1 and against -1
        let expected = [
            (0, 0.0, 1.0, Out, Out),
            (1, 0.0, t_star, Out, Out),
            (1, t_star, 1.0, In, Out),
            (2, 0.0, 0.1 / 1.7, Same, Out),
            (2, 0.1 / 1.7, 1.6 / 1.7, Out, Out),
            (2, 1.6 / 1.7, 1.0, Out, Same),
            (3, 0.0, 1.0 - t_star, Out, In),
            (3, 1.0 - t_star, 1.0, Out, Out),
        ];
        assert_eq!(section.arcs().len(), expected.len());
        for (i, (arc, &(curve, f0, f1, plus, minus))) in
            section.arcs().iter().zip(expected.iter()).enumerate()
        {
            assert_eq!(arc.curve, curve, "arc {i}");
            let (a, b) = fractions(&profile, arc);
            assert!(
                (a - f0).abs() < 1e-12 && (b - f1).abs() < 1e-12,
                "arc {i}: {a} {b}"
            );
            assert_eq!(section.class(i, 1).unwrap(), plus, "arc {i} against +1");
            assert_eq!(section.class(i, -1).unwrap(), minus, "arc {i} against -1");
        }
        // the right flank's lower arc is covered by the copy above it, the bottom's first arc
        // is shared with the copy above it (one face, owned by the earlier sheet)
        assert!(!section.exposed(2, 1, 1).unwrap());
        assert!(section.exposed(2, 1, 0).unwrap());
        assert!(section.exposed(3, 1, 1).unwrap());
        assert!(!section.exposed(5, 1, 1).unwrap());
        assert!(section.exposed(5, 0, 1).unwrap());
        assert!(section.closes(1, 1).is_ok());
        assert!(section.closes(0, 1).is_ok());
        assert!(section.closes(1, 0).is_ok());
        let mut start_cap = section.cap(true, 1).unwrap();
        start_cap.sort_unstable();
        assert_eq!(
            start_cap,
            vec![(0, 0), (1, 0), (4, 0), (5, 0), (6, 0), (6, 1), (7, 0)]
        );
    }

    #[test]
    fn a_section_narrower_than_the_pitch_has_no_arrangement() {
        let profile = polygon(&[(-1.3, 8.0), (-0.7, 8.0), (-0.2875, 6.5), (-1.7125, 6.5)]);
        assert!(arrange_on(&profile, 1.6, 8.0).unwrap().is_none());
    }

    #[test]
    fn a_square_one_pitch_wide_meets_its_neighbour_flank_to_flank() {
        let profile = polygon(&[(0.0, 5.0), (1.0, 5.0), (1.0, 6.0), (0.0, 6.0)]);
        let section = arrange_on(&profile, 1.0, 3.0).unwrap().unwrap();
        assert_eq!(section.reach(), 1);
        let classes: Vec<(usize, Class, Class)> = section
            .arcs()
            .iter()
            .enumerate()
            .map(|(i, a)| {
                (
                    a.curve,
                    section.class(i, 1).unwrap(),
                    section.class(i, -1).unwrap(),
                )
            })
            .collect();
        assert_eq!(
            classes,
            vec![(0, Out, Out), (1, Opp, Out), (2, Out, Out), (3, Out, Opp)]
        );
        assert!(section.closes(1, 1).is_ok());
        let mut start_cap = section.cap(true, 1).unwrap();
        start_cap.sort_unstable();
        assert_eq!(start_cap, vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn flanks_within_tolerance_of_a_neighbouring_turn_are_arranged() {
        // The square's axial extent is one pitch less half the tolerance, so its right flank
        // lies within tol of the left flank of the turn one pitch up: the two turns meet flank
        // to flank. The candidate bound must count that meeting, floor((h + tol) / pitch) = 1,
        // not return no arrangement at floor(h / pitch) = 0.
        let tol = 1e-6;
        let right = 1.0 - tol / 2.0;
        let profile = polygon(&[(0.0, 5.0), (right, 5.0), (right, 6.0), (0.0, 6.0)]);
        let section = arrange_on(&profile, 1.0, 3.0)
            .unwrap()
            .expect("flanks within tolerance of a neighbour must be arranged");
        assert_eq!(section.reach(), 1);
        for (i, arc) in section.arcs().iter().enumerate() {
            if arc.curve == 1 {
                assert_eq!(
                    section.class(i, 1).unwrap(),
                    Opp,
                    "right flank arc {i} against +1"
                );
            }
            if arc.curve == 3 {
                assert_eq!(
                    section.class(i, -1).unwrap(),
                    Opp,
                    "left flank arc {i} against -1"
                );
            }
        }
    }

    #[test]
    fn a_notch_end_cap_keeps_the_wall_that_the_exposed_rule_gives_the_stretch_to() {
        // Section: z in [0, 3], r in [5, 8] minus the notch z in [1, 2.5], r in [7, 8]; pitch 1,
        // three turns. The notch bottom is curve 4, from (z, r) = (2.5, 7) to (1, 7), cut at
        // z = 2 and z = 1.5 by the copies of the notch walls: C = fractions [0, 1/3] (z in
        // [2, 2.5]) and A = fractions [2/3, 1] (z in [1, 1.5]).
        // Copies: C is Same with the copy one pitch up (z in [2, 3.5] holds the same stretch,
        // material below) and Out with the copy one pitch down; A is Same with the copy one
        // pitch down and In with the copy one pitch up. So A - 1 and C - 2 are one stretch,
        // z in [0, 0.5] at r = 7, material below. exposed() gives a Same stretch to the copy
        // with n > 0, so the owner is the wall whose Same copy is +1: C - 2, not A - 1. The end
        // cap (start = false, two copies) must keep (C, -2) and drop (A, -1).
        let profile = polygon(&[
            (0.0, 5.0),
            (3.0, 5.0),
            (3.0, 8.0),
            (2.5, 8.0),
            (2.5, 7.0),
            (1.0, 7.0),
            (1.0, 8.0),
            (0.0, 8.0),
        ]);
        let section = arrange_on(&profile, 1.0, 3.0).unwrap().unwrap();
        assert_eq!(section.reach(), 3);
        let on_notch = |f0: f64, f1: f64| {
            section
                .arcs()
                .iter()
                .position(|arc| {
                    let (a, b) = fractions(&profile, arc);
                    arc.curve == 4 && (a - f0).abs() < 1e-9 && (b - f1).abs() < 1e-9
                })
                .unwrap()
        };
        let c = on_notch(0.0, 1.0 / 3.0);
        let a = on_notch(2.0 / 3.0, 1.0);
        assert_eq!(section.class(c, 1).unwrap(), Same);
        assert_eq!(section.class(c, -1).unwrap(), Out);
        assert_eq!(section.class(a, -1).unwrap(), Same);
        assert_eq!(section.class(a, 1).unwrap(), In);
        let cap = section.cap(false, 2).unwrap();
        assert!(cap.contains(&(c, -2)), "end cap {cap:?}");
        assert!(!cap.contains(&(a, -1)), "end cap {cap:?}");
    }

    #[test]
    fn round_wires_that_only_touch_are_refused() {
        // a circle of radius 1 at r = 10, pitch 2: each turn touches the next along a line
        let section = arrange_on(&round(0.0, 10.0, 1.0), 2.0, 3.0)
            .unwrap()
            .unwrap();
        assert_eq!(section.reach(), 1);
        match section.closes(1, 1) {
            Err(SolidError::InvalidInput { reason, .. }) => assert_eq!(
                reason,
                "neighbouring turns touch along a line without overlapping: the result would not be a solid"
            ),
            other => panic!("expected the touch refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_touch_inside_a_third_turn_is_no_refusal() {
        // a circle of radius 2 at r = 20, pitch 1: the fourth neighbour touches it, and the
        // turns in between cover that touch
        let section = arrange_on(&round(0.0, 20.0, 2.0), 1.0, 6.0)
            .unwrap()
            .unwrap();
        assert_eq!(section.reach(), 4);
        assert!(section.closes(4, 1).is_ok());
        assert!(section.closes(2, 3).is_ok());
    }

    #[test]
    fn closes_uses_relative_shift_across_turns_near_tolerance() {
        // H = 0.5, pitch = 0.49999 at tol = 1e-5: 0.5 - 0.49999 rounds to slightly over 1e-5, so
        // the overlap cut is kept. Shifting both ends independently by m * pitch before subtracting
        // cancels across turns and misclassifies the kept corner as a line touch.
        let profile = polygon(&[(0.0, 6.0), (0.0, 9.0), (0.5, 9.0), (0.5, 6.0)]);
        let section = arrange(
            &Kernel::default(),
            &profile,
            Point3::ZERO,
            Vec3::Z,
            Vec3::X,
            0.49999,
            3.0,
            1e-5,
        )
        .unwrap()
        .unwrap();
        assert_eq!(section.reach(), 1);
        assert!(section.min_arc_span() > 1e-5);
        assert!(section.closes(2, 2).is_ok());
    }
}
