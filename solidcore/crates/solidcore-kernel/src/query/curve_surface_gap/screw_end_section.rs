//! The curve in which an offset screw meets the plane or coaxial cone at its end.
//!
//! On the screw's net the profile parameter `p` fixes the radius, and turning lifts it, so an
//! end square to the axis or coaxial with it is met at one turn `q(p)` for each `p`: an
//! explicit curve, one scalar root per station. It is stored as cubic Hermite spans over `p`,
//! as is its trim `(p, q(p))` on the net, with a station at every knot line the trim crosses,
//! where the net's derivatives change (each span takes its own side's). The error is not
//! estimated from the span width: the distance from each trim's lift to the curve is enclosed
//! over every whole span ([`certified_lift`]), and the spans are halved until it fits.

use crate::blend::fillet_section::form::{hermite_knots, hermite_points_sided};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::Curve;
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::ZONE_TOL_3D;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_sweep::ScrewMotion;
use crate::surface::surface::exact_pieces::{certified_lift, common_trim_interval, trim_unsnapped};
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "query::curve_surface_gap::screw_end_section";

/// Equal cells of the profile searched for where the curve starts and stops on the net.
const CELLS: u32 = 32;
/// The most a span between two knot lines is cut into.
const MOST_CUTS: u32 = 16;
/// Steps of a bracketed root: each at least halves the bracket or is a Newton step inside it.
const STEPS: usize = 100;

/// The end's implicit form: its value, zero on the end, and its gradient.
struct End(Implicit);

impl End {
    fn value(&self, x: Vec3) -> f64 {
        match self.0 {
            Implicit::Plane { origin, normal } => (x - origin).dot(normal),
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let q = x - origin;
                let height = q.dot(axis);
                (q - axis * height).length() - radius - tan_angle * height
            }
            _ => f64::NAN,
        }
    }

    fn gradient(&self, x: Vec3) -> Vec3 {
        match self.0 {
            Implicit::Plane { normal, .. } => normal,
            Implicit::Cone {
                origin,
                axis,
                tan_angle,
                ..
            } => {
                let q = x - origin;
                let radial = q - axis * q.dot(axis);
                radial * (1.0 / radial.length()) - axis * tan_angle
            }
            _ => Vec3::new(f64::NAN, f64::NAN, f64::NAN),
        }
    }

    /// Whether the form runs one way along every helix of the screw within `reach` of the
    /// end's origin, so that each meets the end once: a plane less steep than the helices, or
    /// a cone on the screw's axis to a thousandth of `tolerance`.
    fn is_met_once(&self, motion: &ScrewMotion, radius: f64, reach: f64, tolerance: f64) -> bool {
        let k = motion.axis();
        let lead = motion.pitch().abs() / std::f64::consts::TAU;
        match self.0 {
            Implicit::Plane { normal, .. } => {
                normal.dot(k).abs() * lead > normal.cross(k).length() * radius
            }
            Implicit::Cone {
                origin,
                axis,
                tan_angle,
                ..
            } => {
                let from = origin - motion.origin();
                let beside = (from - k * from.dot(k)).length();
                beside + axis.cross(k).length() * reach <= 1e-3 * tolerance
                    && tan_angle.abs() * lead > tolerance
            }
            _ => false,
        }
    }
}

/// A root of `f` (its value and derivative) between `lo` and `hi`, where it changes sign.
fn root(f: &dyn Fn(f64) -> Result<(f64, f64)>, lo: f64, hi: f64) -> Result<Option<f64>> {
    let (mut lo, mut hi) = (lo, hi);
    let ((at_lo, _), (at_hi, _)) = (f(lo)?, f(hi)?);
    if at_lo == 0.0 {
        return Ok(Some(lo));
    }
    if at_hi == 0.0 {
        return Ok(Some(hi));
    }
    if !(at_lo.is_finite() && at_hi.is_finite()) || (at_lo > 0.0) == (at_hi > 0.0) {
        return Ok(None);
    }
    let mut x = lo + (hi - lo) * (at_lo / (at_lo - at_hi));
    for _ in 0..STEPS {
        let (value, rate) = f(x)?;
        if !value.is_finite() {
            return Ok(None);
        }
        if value == 0.0 {
            break;
        }
        if (value > 0.0) == (at_lo > 0.0) {
            lo = x;
        } else {
            hi = x;
        }
        let newton = x - value / rate;
        let next = if lo < newton && newton < hi {
            newton
        } else {
            0.5 * (lo + hi)
        };
        let moved = (next - x).abs();
        x = next;
        if moved <= 4.0 * f64::EPSILON * (1.0 + x.abs()) {
            break;
        }
    }
    Ok(Some(x))
}

/// The screw's net and the end, over the profile parameter `p` and the turn parameter `q`.
struct Meeting<'a> {
    net: &'a BSplineSurface,
    end: End,
    /// The net's `u` is the turn.
    swapped: bool,
    turns: [f64; 2],
}

/// The net at a point of the curve: the point, its two partials and the turn's rate.
struct Jet {
    point: Vec3,
    curve_rate: Vec3,
    turn_rate: f64,
}

impl Meeting<'_> {
    fn uv(&self, p: f64, q: f64) -> Vec3 {
        if self.swapped {
            Vec3::new(q, p, 0.0)
        } else {
            Vec3::new(p, q, 0.0)
        }
    }

    /// The point and the partials by `p` and by `q`, from the given sides of the knot lines.
    fn partials(&self, p: f64, q: f64, p_side: Side, q_side: Side) -> Result<Option<[Vec3; 3]>> {
        let at = self.uv(p, q);
        let (u_side, v_side) = if self.swapped {
            (q_side, p_side)
        } else {
            (p_side, q_side)
        };
        let flags = EvaluateFlags {
            u_side,
            v_side,
            only_upper_half: false,
            non_zero_tangents: false,
        };
        let d = self.net.evaluate(Point2::new(at.x, at.y), 1, 1, flags)?;
        let (Some(s), Some(du), Some(dv)) = (
            d.first().and_then(|r| r.first()).copied(),
            d.get(1).and_then(|r| r.first()).copied(),
            d.first().and_then(|r| r.get(1)).copied(),
        ) else {
            return Ok(None);
        };
        Ok(Some(if self.swapped {
            [s, dv, du]
        } else {
            [s, du, dv]
        }))
    }

    /// The end's form and its rate along `p` or, for `along_turn`, along `q`.
    fn form(&self, p: f64, q: f64, along_turn: bool) -> Result<(f64, f64)> {
        let Some([s, by_p, by_q]) = self.partials(p, q, Side::Left, Side::Left)? else {
            return Ok((f64::NAN, f64::NAN));
        };
        let rate = if along_turn { by_q } else { by_p };
        Ok((self.end.value(s), self.end.gradient(s).dot(rate)))
    }

    /// The turn at which the profile's point `p` meets the end, on the net.
    fn turn(&self, p: f64) -> Result<Option<f64>> {
        let [lo, hi] = self.turns;
        root(&|q| self.form(p, q, true), lo, hi)
    }

    fn jet(&self, p: f64, q: f64, p_side: Side, q_side: Side) -> Result<Option<Jet>> {
        let Some([point, by_p, by_q]) = self.partials(p, q, p_side, q_side)? else {
            return Ok(None);
        };
        let gradient = self.end.gradient(point);
        let turn_rate = -gradient.dot(by_p) / gradient.dot(by_q);
        Ok(turn_rate.is_finite().then(|| Jet {
            point,
            curve_rate: by_p + by_q * turn_rate,
            turn_rate,
        }))
    }

    /// The curve's stretch on the net, as points `(p, q)` in order; `None` where it leaves the
    /// net and comes back.
    fn stretch(&self, [from, to]: [f64; 2]) -> Result<Option<Vec<(f64, f64)>>> {
        let mut found = Vec::new();
        for i in 0..=CELLS {
            let p = from + (to - from) * (f64::from(i) / f64::from(CELLS));
            found.push((p, self.turn(p)?));
        }
        let (Some(first), Some(last)) = (
            found.iter().position(|(_, q)| q.is_some()),
            found.iter().rposition(|(_, q)| q.is_some()),
        ) else {
            return Ok(None);
        };
        let mut points = Vec::new();
        for &(p, q) in found.iter().take(last + 1).skip(first) {
            let Some(q) = q else {
                return Ok(None);
            };
            points.push((p, q));
        }
        // the last point on the net between one on it and one off it
        let edge = |on: Option<&(f64, f64)>, off: Option<&(f64, Option<f64>)>| -> Result<_> {
            let (Some(&(mut p, mut q)), Some(&(mut out, _))) = (on, off) else {
                return Ok(None);
            };
            for _ in 0..40 {
                let mid = 0.5 * (p + out);
                match self.turn(mid)? {
                    Some(at) => (p, q) = (mid, at),
                    None => out = mid,
                }
            }
            Ok(Some((p, q)))
        };
        let before = first.checked_sub(1).and_then(|i| found.get(i));
        let start = edge(points.first(), before)?;
        let end = edge(points.last(), found.get(last + 1))?;
        if let Some(start) = start.filter(|s| points.first() != Some(s)) {
            points.insert(0, start);
        }
        if let Some(end) = end.filter(|e| points.last() != Some(e)) {
            points.push(end);
        }
        Ok((points.len() > 1).then_some(points))
    }

    /// The stations where the curve crosses a knot line of the net, between its two ends.
    fn breaks(&self, points: &[(f64, f64)]) -> Result<Option<Vec<(f64, f64)>>> {
        let (Some(&start), Some(&end), Some(nurb)) =
            (points.first(), points.last(), self.net.gw_nurb())
        else {
            return Ok(None);
        };
        let (p_knots, q_knots) = if self.swapped {
            (nurb.v_knots(), nurb.u_knots())
        } else {
            (nurb.u_knots(), nurb.v_knots())
        };
        let mut stations = vec![start, end];
        for &p in p_knots {
            if start.0 < p && p < end.0 {
                let Some(q) = self.turn(p)? else {
                    return Ok(None);
                };
                stations.push((p, q));
            }
        }
        for pair in points.windows(2) {
            let &[(pa, qa), (pb, qb)] = pair else {
                continue;
            };
            for &q in q_knots {
                if (qa < q && q < qb) || (qb < q && q < qa) {
                    let p = match root(&|p| self.form(p, q, false), pa, pb)? {
                        Some(p) => p,
                        // (the knot line runs through one of the two points, to a rounding)
                        None if (q - qa).abs() <= 1e-12 * (1.0 + q.abs()) => pa,
                        None if (q - qb).abs() <= 1e-12 * (1.0 + q.abs()) => pb,
                        None => return Ok(None),
                    };
                    stations.push((p, q));
                }
            }
        }
        stations.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A knot has its multiplicity's copies, two knot lines can cross on the curve, and a thread
        // moved once before can have a knot line a hair from the end it is given now. A span that
        // short is a point to the body's check, so the span beside it runs over the knot line, and
        // its lift is enclosed as any other's.
        let near = 1e-9 * (end.0 - start.0);
        let mut kept: Vec<((f64, f64), Vec3)> = Vec::new();
        for (p, q) in stations {
            let at = self.uv(p, q);
            let x = self.net.evaluate_point(Point2::new(at.x, at.y))?;
            let apart = kept.last().is_none_or(|&((from, _), beside)| {
                p - from > near && x.distance(beside) > ZONE_TOL_3D
            });
            if apart {
                kept.push(((p, q), x));
            } else if p >= end.0 && kept.len() > 1 {
                // (the end itself stays, and the knot line before it goes)
                kept.pop();
                kept.push(((p, q), x));
            }
        }
        let mut stations: Vec<(f64, f64)> = kept.into_iter().map(|(at, _)| at).collect();
        if let Some(last) = stations.last_mut().filter(|last| last.0 > start.0) {
            *last = end;
        }
        Ok((stations.len() > 1).then_some(stations))
    }

    /// The curve and its trim on the net, each span between `stations` cut in `cuts`.
    fn spans(&self, stations: &[(f64, f64)], cuts: u32) -> Result<Option<[Curve; 2]>> {
        let mut at = Vec::new();
        for pair in stations.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            at.push(a);
            for i in 1..cuts {
                let p = a.0 + (b.0 - a.0) * (f64::from(i) / f64::from(cuts));
                let Some(q) = self.turn(p)? else {
                    return Ok(None);
                };
                at.push((p, q));
            }
        }
        at.extend(stations.last());
        // the jets of each span's two ends, on that span's own side of the knot lines
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        for pair in at.windows(2) {
            let &[(pa, qa), (pb, qb)] = pair else {
                continue;
            };
            let (starting, ending) = if qb >= qa {
                (Side::Left, Side::Right)
            } else {
                (Side::Right, Side::Left)
            };
            let (Some(a), Some(b)) = (
                self.jet(pa, qa, Side::Left, starting)?,
                self.jet(pb, qb, Side::Right, ending)?,
            ) else {
                return Ok(None);
            };
            starts.push(a);
            ends.push(b);
        }
        let (Some(first), Some(last)) = (starts.first(), ends.last()) else {
            return Ok(None);
        };
        let points: Vec<Vec3> = starts.iter().chain([last]).map(|j| j.point).collect();
        // (the rate into the first station and out of the last are read by no span)
        let out_of = |rate: &dyn Fn(&Jet) -> Vec3| -> Vec<Vec3> {
            starts.iter().chain([last]).map(rate).collect()
        };
        let into = |rate: &dyn Fn(&Jet) -> Vec3| -> Vec<Vec3> {
            [first].into_iter().chain(&ends).map(rate).collect()
        };
        let trim_rate = |j: &Jet| self.uv(1.0, j.turn_rate);
        let trim: Vec<Vec3> = at.iter().map(|&(p, q)| self.uv(p, q)).collect();
        let s: Vec<f64> = at.iter().map(|x| x.0).collect();
        let (knots, multiplicities) = hermite_knots(&s);
        let made = |dim, points: &[Vec3]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim,
                degree: 3,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &multiplicities,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .map(Curve::from)
        };
        let curve = hermite_points_sided(
            &s,
            &points,
            &out_of(&|j| j.curve_rate),
            &into(&|j| j.curve_rate),
        );
        let trim = hermite_points_sided(&s, &trim, &out_of(&trim_rate), &into(&trim_rate));
        Ok(Some([made(3, &curve)?, made(2, &trim)?]))
    }

    /// Whether some point inside a span of `curve` lies farther than `tolerance` from its `trim`
    /// on the net: no bound of the whole then fits it. Its spans are those of [`Self::spans`].
    fn strays(
        &self,
        k: &Kernel,
        stations: &[(f64, f64)],
        cuts: u32,
        (curve, trim): (&Curve, &Curve),
        tolerance: f64,
    ) -> bool {
        let allowed = tolerance * (1.0 + 1e-6);
        stations.windows(2).any(|pair| {
            let &[(a, _), (b, _)] = pair else {
                return false;
            };
            (0..cuts).any(|i| {
                [0.25, 0.5, 0.75].into_iter().any(|part| {
                    let t = a + (b - a) * ((f64::from(i) + part) / f64::from(cuts));
                    let (Ok(at), Ok(uv)) = (curve.evaluate_point(k, t), trim.evaluate_point(k, t))
                    else {
                        return false;
                    };
                    self.net
                        .evaluate_point(Point2::new(uv.x, uv.y))
                        .is_ok_and(|on| on.distance(at) > allowed)
                })
            })
        })
    }
}

impl Surface {
    /// Intersects this offset screw with a parameter-preserving extension of the plane or
    /// coaxial cone at its end: one curve, cut where it crosses the end's seam or bounds, each
    /// piece with its trim on both surfaces. Both trims' lifts lie within `lift` of it on the
    /// nets the surfaces are written as. Its deviation bounds the distance to both surfaces'
    /// definitions, the certified error of the screw's net included, and is at most `most`. The
    /// curve runs up the profile, whichever surface is first.
    ///
    /// Returns `None` where the surfaces do not qualify, the end may be met more than once by
    /// a helix, or a distance is not enclosed within `lift` and `most`. The caller can then use
    /// the general surface intersection.
    ///
    /// # Errors
    ///
    /// Propagates cancellation and unmet kernel dependencies.
    #[allow(clippy::too_many_arguments)] // The two surface domains and their order belong to the intersection.
    pub fn offset_screw_end_section(
        &self,
        k: &Kernel,
        wall_domain: &Extent2d,
        end_source: &Surface,
        end_extension: &Surface,
        end_domain: &Extent2d,
        [lift, most]: [f64; 2],
        wall_first: bool,
    ) -> Result<Option<SurfaceIntersection>> {
        let Some(mut section) = ignored(self.end_section(
            k,
            wall_domain,
            end_source,
            end_extension,
            end_domain,
            [lift, most],
        ))?
        .flatten() else {
            return Ok(None);
        };
        if !wall_first {
            std::mem::swap(
                &mut section.surface1_uv_curves,
                &mut section.surface2_uv_curves,
            );
        }
        Ok(Some(section))
    }

    /// The point of this offset screw's net on both the coaxial `land` and `end`, from the
    /// definition's profile and turn parameters `near` it. The net strays from its definition
    /// by its fit, and a screw rises so little in a turn that its corner on an end lies many
    /// times that far round. The edges that meet at the corner lie on the net, so it does too.
    ///
    /// Returns `None` where the surfaces do not qualify, or the steps leave the net or do not
    /// come within a thousandth of `tolerance` of both.
    ///
    /// # Errors
    ///
    /// Those of the net's evaluation.
    pub fn offset_screw_corner(
        &self,
        near: [f64; 2],
        land: &Surface,
        end: &Surface,
        tolerance: f64,
    ) -> Result<Option<Vec3>> {
        let (Some(sweep), SurfaceKind::BSpline(net)) = (self.kept_sweep(), self.kind()) else {
            return Ok(None);
        };
        let (Some(land), Some(end)) = (AnalyticSupport::of(land), AnalyticSupport::of(end)) else {
            return Ok(None);
        };
        let land = End(land.implicit());
        let (a, b, swapped) = sweep.definition_map();
        let meeting = Meeting {
            net,
            end: End(end.implicit()),
            swapped,
            turns: [near[1]; 2],
        };
        let natural = net.natural_uv_domain();
        let mut at = [(near[0] - a[0]) / b[0], (near[1] - a[1]) / b[1]];
        // (each step squares the error, which starts at the net's fit)
        for _ in 0..8 {
            let [p, q] = at;
            let uv = meeting.uv(p, q);
            if !natural.contains_point(Point2::new(uv.x, uv.y), 0.0) {
                return Ok(None);
            }
            let Some([x, by_p, by_q]) = meeting.partials(p, q, Side::Left, Side::Left)? else {
                return Ok(None);
            };
            let (f, g) = (land.value(x), meeting.end.value(x));
            if f.abs().max(g.abs()) <= 1e-3 * tolerance {
                return Ok(Some(x));
            }
            let (df, dg) = (land.gradient(x), meeting.end.gradient(x));
            let ([fp, fq], [gp, gq]) = ([df.dot(by_p), df.dot(by_q)], [dg.dot(by_p), dg.dot(by_q)]);
            let area = fp * gq - fq * gp;
            if !area.is_normal() {
                return Ok(None);
            }
            at = [p + (g * fq - f * gq) / area, q + (f * gp - g * fp) / area];
        }
        Ok(None)
    }

    fn end_section(
        &self,
        k: &Kernel,
        wall_domain: &Extent2d,
        end_source: &Surface,
        end_extension: &Surface,
        end_domain: &Extent2d,
        [lift, most]: [f64; 2],
    ) -> Result<Option<SurfaceIntersection>> {
        let (Some(sweep), SurfaceKind::BSpline(net)) = (self.kept_sweep(), self.kind()) else {
            return Ok(None);
        };
        let Some(motion) = sweep.screw().filter(|m| m.law().is_none()) else {
            return Ok(None);
        };
        // What the net's own distance from the definition leaves of `most` is the lifts'.
        let net_error = Ivl::from(sweep.bound());
        let tolerance = lift.min((Ivl::from(most) - net_error).lo);
        if !(tolerance.is_finite() && tolerance > 0.0)
            || sweep.is_label()
            || sweep.normal_offset_source().is_none()
            || self.owner().is_some()
            || end_extension.owner().is_some()
        {
            return Ok(None);
        }
        let Some(support @ (AnalyticSupport::Plane { .. } | AnalyticSupport::Cone { .. })) =
            AnalyticSupport::of(end_source)
        else {
            return Ok(None);
        };
        let natural = net.natural_uv_domain();
        if !(natural.contains_point(wall_domain.min(), 0.0)
            && natural.contains_point(wall_domain.max(), 0.0))
        {
            return Ok(None);
        }
        k.check_cancelled(OP)?;
        let (_, _, swapped) = sweep.definition_map();
        let (profile, turns) = if swapped {
            (wall_domain.v_interval(), wall_domain.u_interval())
        } else {
            (wall_domain.u_interval(), wall_domain.v_interval())
        };
        let meeting = Meeting {
            net,
            end: End(support.implicit()),
            swapped,
            turns: [turns.min(), turns.max()],
        };
        // the screw's largest radius and its farthest point from the end's origin: the radius
        // is the profile's, which runs one way between its ends, and the height is the turn's
        let (Implicit::Plane { origin, .. } | Implicit::Cone { origin, .. }) = meeting.end.0 else {
            return Ok(None);
        };
        let (mut radius, mut reach) = (0.0_f64, 0.0_f64);
        for p in [profile.min(), profile.max()] {
            for q in meeting.turns {
                let at = meeting.uv(p, q);
                let x = net.evaluate_point(Point2::new(at.x, at.y))?;
                let from = x - motion.origin();
                radius = radius.max((from - motion.axis() * from.dot(motion.axis())).length());
                reach = reach.max((x - origin).dot(motion.axis()).abs());
            }
        }
        if !meeting
            .end
            .is_met_once(motion, radius, reach + radius, tolerance)
        {
            return Ok(None);
        }
        let Some(points) = meeting.stretch([profile.min(), profile.max()])? else {
            return Ok(None);
        };
        let Some(stations) = meeting.breaks(&points)? else {
            return Ok(None);
        };

        // The end's trims are dropped on its analytic form, as the extension keeps its
        // parameters, and certified on the extension as it is written.
        let labelled;
        let onto = if let SurfaceKind::BSpline(form) = end_extension.kind() {
            labelled = support.build(k, form.copy())?;
            if labelled.natural_uv_domain_with_nurb(k)?
                != end_extension.natural_uv_domain_with_nurb(k)?
            {
                return Ok(None);
            }
            &labelled
        } else {
            end_extension
        };
        // The trim's lift from the curve, over whole spans, on the net itself. A curve that only
        // just fits the net can miss the tolerance on the end or on a piece: cut finer, too.
        let chart = Surface::from(net.clone_exact_shared());
        let mut cuts = 1;
        loop {
            k.check_cancelled(OP)?;
            let Some([curve, trim]) = meeting.spans(&stations, cuts)? else {
                return Ok(None);
            };
            let whole = curve.natural_interval();
            // (no proof is tried of a curve that a few points show to miss)
            let lift = if meeting.strays(k, &stations, cuts, (&curve, &trim), tolerance) {
                None
            } else {
                let lift = certified_lift(k, &chart, &trim, &curve, whole, tolerance);
                ignored(lift)?
            };
            if let Some(gap) = lift {
                let ends = [onto, end_extension];
                let made = end_pieces(k, &chart, ends, end_domain, (&curve, &trim, gap), tolerance);
                if let Some(mut section) = ignored(made)? {
                    for deviation in &mut section.deviations {
                        *deviation = (Ivl::from(*deviation) + net_error).hi;
                    }
                    let kept = !section.curves_3d.is_empty()
                        && section.deviations.iter().all(|&d| d <= most);
                    return Ok(kept.then_some(section));
                }
            }
            if cuts == MOST_CUTS {
                return Ok(None);
            }
            cuts *= 2;
        }
    }
}

/// Whether a stretch of `curve` without one of the `trims` lies on `onto`, inside `end_domain`.
///
/// The drop starts a piece only where the curve is within the drop's own tolerance of the
/// surface. A piece that starts between two stations, at the seam, starts where a coarse curve
/// is farthest off, and is left out without an error. A stretch past the end's bounds has no
/// piece either, and is not missed.
///
/// # Errors
///
/// Those of the evaluations and the point solve.
fn misses_a_stretch(
    k: &Kernel,
    onto: &Surface,
    end_domain: &Extent2d,
    curve: &Curve,
    trims: &[Curve],
    tolerance: f64,
) -> Result<bool> {
    let whole = curve.natural_interval();
    let mut kept: Vec<(f64, f64)> = trims
        .iter()
        .map(|t| (t.natural_interval().min(), t.natural_interval().max()))
        .collect();
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    kept.push((whole.max(), whole.max()));
    let (across, along) = (end_domain.u_interval(), end_domain.v_interval());
    let inside = |over: &Extent1d, x: f64| {
        let edge = 1e-9 * over.length();
        over.min() + edge < x && x < over.max() - edge
    };
    let mut from = whole.min();
    for (start, end) in kept {
        if start - from > 1e-9 * whole.length() {
            for part in [0.125, 0.5, 0.875] {
                let point = curve.evaluate_point(k, from + part * (start - from))?;
                let feet = onto.global_point_solve_point_test_off::<NoObject>(
                    k,
                    Some(NoObject),
                    end_domain,
                    SolverOperation::Normalize,
                    point,
                    tolerance,
                    Some(tolerance),
                    SolutionRequested::All,
                )?;
                for foot in feet.as_slice() {
                    let uv = Point2::new(foot.start.param(0)?, foot.start.param(1)?);
                    if inside(&across, uv.x)
                        && inside(&along, uv.y)
                        && onto.evaluate_point(k, uv)?.distance(point) <= tolerance
                    {
                        return Ok(true);
                    }
                }
            }
        }
        from = from.max(end);
    }
    Ok(false)
}

/// The `curve` with its `trim` on the net `chart`, `wall_gap` from it, cut where it crosses the
/// end's seam or bounds: each piece with its trims on both, the end's dropped on `onto` and
/// certified on `extension`.
///
/// # Errors
///
/// A trim farther than `tolerance` from its piece, a stretch of the curve on the end that has no
/// piece, and those of the drop.
fn end_pieces(
    k: &Kernel,
    chart: &Surface,
    [onto, extension]: [&Surface; 2],
    end_domain: &Extent2d,
    (curve, trim, wall_gap): (&Curve, &Curve, f64),
    tolerance: f64,
) -> Result<SurfaceIntersection> {
    let whole = curve.natural_interval();
    let dropped = onto.drop_and_trim_curve::<NoObject>(
        k,
        end_domain,
        curve,
        &whole,
        tolerance / 16.0,
        true,
        true,
        None,
    )?;
    if misses_a_stretch(k, onto, end_domain, curve, &dropped.uv_curves, tolerance)? {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a stretch of the curve on the end was not dropped",
        });
    }
    let mut section = SurfaceIntersection::default();
    for end_trim in dropped.uv_curves {
        k.check_cancelled(OP)?;
        let (mut piece, mut wall_trim, mut end_trim) = (curve.copy(k)?, trim.copy(k)?, end_trim);
        let mut gap = wall_gap;
        let mut over = end_trim.natural_interval();
        if over != whole {
            over = common_trim_interval(k, &[&piece, &wall_trim, &end_trim], over, OP)?;
            for c in [&mut piece, &mut wall_trim, &mut end_trim] {
                trim_unsnapped(k, c, over, OP)?;
            }
            gap = certified_lift(k, chart, &wall_trim, &piece, over, tolerance)?;
        }
        let end_gap = certified_lift(k, extension, &end_trim, &piece, over, tolerance)?;
        section.curves_3d.push(piece);
        section.surface1_uv_curves.push(Some(wall_trim));
        section.surface2_uv_curves.push(Some(end_trim));
        section.curve_types.push(TsectCurveType::Crossing);
        section.deviations.push(gap.max(end_gap));
    }
    Ok(section)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bracketed_root_survives_a_flat_start_and_needs_a_sign_change() {
        let cubic = |x: f64| Ok((x * x * x - 8.0, 3.0 * x * x));
        let found = root(&cubic, 0.0, 5.0).unwrap().unwrap();
        assert!((found - 2.0).abs() <= 1e-14);
        assert_eq!(root(&cubic, 2.0, 5.0).unwrap(), Some(2.0));
        assert_eq!(root(&cubic, 3.0, 5.0).unwrap(), None);
    }

    #[test]
    fn an_end_is_taken_only_where_every_helix_meets_it_once() {
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let once = |form| End(form).is_met_once(&motion, 5.0, 10.0, 1e-6);
        let plane = |tilt: f64| Implicit::Plane {
            origin: Vec3::Z,
            normal: Vec3::new(tilt, 0.0, (1.0 - tilt * tilt).sqrt()),
        };
        // the helix of radius 5 climbs 1.5 a turn, a slope of 0.0477
        assert!(once(plane(0.0)) && once(plane(0.04)) && !once(plane(0.05)));
        let cone = |beside, tan_angle| Implicit::Cone {
            origin: Vec3::new(beside, 0.0, 1.0),
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle,
        };
        assert!(once(cone(0.0, -1.0)) && once(cone(1e-10, 1.0)));
        assert!(!once(cone(1e-6, 1.0)) && !once(cone(0.0, 0.0)));
    }
}
