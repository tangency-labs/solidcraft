//! The arcs a domain side cuts a thin crossing loop into (solidcraft#38841).
//!
//! Not upstream. Two surfaces a hair from touching along a whole curve cross in a loop round a
//! long thin sliver: a ring in a ball that touches it all round, but for the ball's centre a
//! hair off the ring's axis. The ring's seam is its outer equator, the curve they nearly touch
//! along, so it runs the length of the sliver and cuts the loop into an arc on each side of it.
//!
//! `FindInteriorCurves` traced such an arc and dropped it: it starts where the normals are
//! nearly parallel and does not close, which is how a trace looks that wanders in the band of a
//! contact. Nor is the trace a good arc. At the sliver's two tips the gap between the surfaces
//! is below the tolerance over a stretch many times longer than the sliver is wide, and the
//! trace runs on along the seam through it, so the two arcs do not end at the same points.
//!
//! Here a trace on probation is first proved to be a crossing: going out from a point of it
//! across the curve, the two sides come to lie clear of the other surface on opposite sides of
//! it ([`prove`]; along a contact both come to lie on one side). The arc is then found without
//! stepping along it, each point of it a root in one unknown between two points of opposite
//! sides. Its tips are the roots of the height of the side itself over the other surface, so the
//! arcs on the two sides of a seam end at the same points. The root is sought on rays, at even
//! angles once the arc is scaled to a half circle about the middle between two tips, or to a quarter
//! of one where it leaves a domain at one end. So it is followed round a tip that bulges past the
//! root on the side, as it does where the loop lies a little more on one side of the seam than on the
//! other (the ball's centre a hair along the ring's axis too). An arc that leaves a domain at both
//! ends is sought straight across from the side.
//!
//! An arc traced from a point where the domain's side itself crosses the other surface ends no more
//! surely at a far tip than one traced from inside, so it is found the same way
//! ([`end_at_the_tips`], #39711).
//!
//! Only for surfaces that are exact: an analytic kind, or a NURBS form proved exact by
//! [`crate::surface::recognise::analytic_of`]. Fitted ones cross each other all along a
//! contact, by what their fits are off. A loop whose tips turn in less than twenty tolerances
//! is left out, as before: the B-spline check takes an edge that turns in under nine for a
//! kink, and a span within the tolerance of the tip can turn about half as wide as the tip does.

use core::cell::Cell;

use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Point3;
use crate::intersect::surface_intersector::p1::{
    surface_evaluate_normal, surface_local_point_solve, IntersectionPointType, SrfIndex,
    SurfaceIntersector, TsectId, TsectPnt,
};
use crate::intersect::surface_intersector::p2::drop_crv_deriv;
use crate::kernel::Kernel;
use crate::math::{det, min2, EFF_ZERO, PI};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

/// Steps along the side in search of the arc's ends.
const SIDE_STEPS: u32 = 64;
/// Spans the arc starts with.
const SPANS: u32 = 32;
/// Points at which a span that keeps failing its accuracy test gives the arc up.
const MOST_POINTS: usize = 4000;
/// Tolerances the two sides of a crossing part by at least. Two cones two tolerances apart cross
/// too, but at their rims no order of the faces round an edge can be told, and as one cone they join.
/// These are 1e-4 mm for a body's 1e-5: a sliver ten of its tolerances high. A lower one is not proved
/// here, so it is neither followed nor refused.
const CLEAR_TOLERANCES: f64 = 20.0;
/// Tolerances the tips of a loop turn in at least.
const TIP_TOLERANCES: f64 = 20.0;
/// Tolerances an exact root lies off either surface at most.
const EXACT: f64 = 1e-4;

/// A side of one surface's domain with a crossing beside it.
struct Side<'a, 's> {
    si: &'a SurfaceIntersector<'s>,
    /// The surface whose domain it is a side of.
    on: SrfIndex,
    /// Whether the side runs along `u` (at a fixed `v`).
    along_u: bool,
    /// The parameter fixed along it.
    value: f64,
    /// The parameters of the crossing point found: along the side, and across from it.
    point: (f64, f64),
    /// The other surface's parameters under the point last asked for.
    foot: Cell<Point2>,
    /// Whether the arc is followed for a boolean's second try ([`Kernel::with_side_pieces`]): up to
    /// a seam of the other surface, and from a tip to an end that is none, too.
    joined: bool,
}

/// A point of the arc: its parameter along the side, and the point on both surfaces.
type ArcPoint = (f64, TsectPnt);

const fn other(s: SrfIndex) -> SrfIndex {
    match s {
        SrfIndex::First => SrfIndex::Second,
        SrfIndex::Second => SrfIndex::First,
    }
}

fn exact_kind(s: &Surface) -> bool {
    matches!(
        s.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// Whether `s` is exact: an analytic kind, or a NURBS form that [`crate::surface::recognise::analytic_of`]
/// proves exact at zero tolerance.
fn exact(k: &Kernel, s: &Surface) -> Result<bool> {
    if exact_kind(s) {
        return Ok(true);
    }
    match crate::surface::recognise::analytic_of(k, s, 0.0) {
        Ok(Some(recognised)) => Ok(recognised.exact),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(None) | Err(_) => Ok(false),
    }
}

/// The side with the deepest crossing beside it that a point of the curve just traced proves:
/// going out from the point on one surface, straight across towards the side and as far the
/// other way, the two points come to lie more than [`CLEAR_TOLERANCES`] off the other surface on
/// opposite sides of it, and stay on them all the way to the domain side. `None` where no point
/// tried shows it.
///
/// # Errors
///
/// Those of the evaluations and of the drops onto the other surface.
fn prove<'a, 's>(
    k: &Kernel,
    si: &'a SurfaceIntersector<'s>,
    joined: bool,
) -> Result<Option<Side<'a, 's>>> {
    if si.doing_self_intersection
        || !exact(k, si.surface(SrfIndex::First))?
        || !exact(k, si.surface(SrfIndex::Second))?
    {
        return Ok(None);
    }
    let pnts = si.curve_points();
    let mut found: Option<(Side<'_, '_>, f64)> = None;
    for eighths in 1..8 {
        let Some(&id) = pnts.get(pnts.len() * eighths / 8) else {
            continue;
        };
        let point = si.point(id)?;
        let uvs = [
            point.uv_pos(SrfIndex::First),
            point.uv_pos(SrfIndex::Second),
        ];
        if let Some((side, depth)) = deepest(k, si, uvs, joined)? {
            if found.as_ref().is_none_or(|(_, most)| depth > *most) {
                found = Some((side, depth));
            }
        }
    }
    Ok(found.map(|(side, _)| side))
}

/// The side with the deepest crossing beside it that the point with the parameters `uvs` proves, and
/// how deep it is.
fn deepest<'a, 's>(
    k: &Kernel,
    si: &'a SurfaceIntersector<'s>,
    uvs: [Point2; 2],
    joined: bool,
) -> Result<Option<(Side<'a, 's>, f64)>> {
    let clear = CLEAR_TOLERANCES * si.this_approx_tol_3d;
    let (mut most, mut found) = (clear, None);
    let [first, second] = uvs;
    for (on, uv, foot) in [
        (SrfIndex::First, first, second),
        (SrfIndex::Second, second, first),
    ] {
        let dom = si.domain(on);
        for (along_u, value) in [
            (false, dom.min().x),
            (false, dom.max().x),
            (true, dom.min().y),
            (true, dom.max().y),
        ] {
            let side = Side {
                si,
                on,
                along_u,
                value,
                point: if along_u { (uv.x, uv.y) } else { (uv.y, uv.x) },
                foot: Cell::new(foot),
                joined,
            };
            if let Some(depth) = side.crossing_depth(k, clear)? {
                if depth > most {
                    most = depth;
                    found = Some((side, depth));
                }
            }
        }
    }
    Ok(found)
}

impl Side<'_, '_> {
    fn domain(&self) -> Extent2d {
        *self.si.domain(self.on)
    }

    /// The domain's interval along the side.
    fn along(&self) -> (f64, f64) {
        let (lo, hi) = (self.domain().min(), self.domain().max());
        if self.along_u {
            (lo.x, hi.x)
        } else {
            (lo.y, hi.y)
        }
    }

    fn uv(&self, w: f64, a: f64) -> Point2 {
        self.domain().clamp_point(if self.along_u {
            Point2::new(w, a)
        } else {
            Point2::new(a, w)
        })
    }

    fn position(&self, k: &Kernel, w: f64, a: f64) -> Result<Point3> {
        self.si.surface(self.on).evaluate_point(k, self.uv(w, a))
    }

    /// The point the crossing was found at.
    fn found_at(&self, k: &Kernel) -> Result<Point3> {
        self.position(k, self.point.0, self.point.1)
    }

    /// How far the point at `w` along the side and `a` across lies along the other surface's
    /// normal, `None` where it has no foot inside the other surface's domain.
    fn height(&self, k: &Kernel, w: f64, a: f64) -> Result<Option<f64>> {
        let p = self.position(k, w, a)?;
        let (surface, dom) = (
            self.si.surface(other(self.on)),
            self.si.domain(other(self.on)),
        );
        let (found, [u, v]) = surface_local_point_solve(k, surface, dom, p, self.foot.get())?;
        if !found {
            return Ok(None);
        }
        let foot = Point2::new(u, v);
        if self.joined && self.is_across_a_seam(foot) {
            return Ok(None);
        }
        let normal = surface_evaluate_normal(k, surface, foot)?;
        let off = p - surface.evaluate_point(k, foot)?;
        // a foot held at the domain's side is not under the point
        let aside = off.cross(normal).length();
        if aside > 1e-3 * off.length() + 1e-2 * self.si.this_approx_tol_3d {
            return Ok(None);
        }
        self.foot.set(foot);
        Ok(Some(off.dot(normal)))
    }

    /// Whether `foot` lies past a seam of the other surface from the foot last found: the arc ends
    /// at that seam, as a trace does.
    fn is_across_a_seam(&self, foot: Point2) -> bool {
        let (i, last) = (other(self.on) as usize, self.foot.get());
        let dom = self.si.domain(other(self.on));
        let far = |a: f64, b: f64, lo: f64, hi: f64| (a - b).abs() > 0.5 * (hi - lo);
        let (lo, hi) = (dom.min(), dom.max());
        (self.si.closed_u.get(i) == Some(&true) && far(foot.x, last.x, lo.x, hi.x))
            || (self.si.closed_v.get(i) == Some(&true) && far(foot.y, last.y, lo.y, hi.y))
    }

    /// The lesser of the heights at the side and as far across the curve from it, when they are
    /// more than `clear` and on opposite sides, and the crossing at the point is what parts them.
    fn crossing_depth(&self, k: &Kernel, clear: f64) -> Result<Option<f64>> {
        let (w, at) = self.point;
        let start = self.foot.get();
        let mut depth = None;
        for halvings in (0..=8).rev() {
            let step = (self.value - at) * det::powi(0.5, halvings);
            self.foot.set(start);
            let near = self.height(k, w, at + step)?;
            self.foot.set(start);
            let far = self.height(k, w, at - step)?;
            let (Some(near), Some(far)) = (near, far) else {
                return Ok(None);
            };
            let least = min2(near.abs(), far.abs());
            if least > clear {
                if near * far > 0.0 {
                    return Ok(None);
                }
                depth = Some(least);
            }
        }
        self.foot.set(start);
        Ok(depth)
    }

    /// Where across from the side at `w` the surfaces cross: the root between the side, on the
    /// sliver's own side `sign` of the other surface, and a point beyond it. `near` is about how
    /// far across it lies.
    fn across(&self, k: &Kernel, w: f64, sign: f64, near: f64) -> Result<Option<f64>> {
        let near = if near == 0.0 {
            self.point.1 - self.value
        } else {
            near
        };
        let a = self.root(k, |r| (w, self.value + r), sign, near, 2.0)?;
        Ok(a.map(|r| self.value + r))
    }

    /// Where on `path` from `0` outward the surfaces cross, as [`first_root`] finds it.
    fn root(
        &self,
        k: &Kernel,
        path: impl Fn(f64) -> (f64, f64),
        sign: f64,
        reach: f64,
        growth: f64,
    ) -> Result<Option<f64>> {
        let height = |r: f64| {
            let (w, a) = path(r);
            self.height(k, w, a)
        };
        let narrow = 1e-15 * self.value.abs().max(1.0);
        first_root(height, sign, reach, growth, narrow, self.joined)
    }

    /// The arc's end along the side from the point found towards `limit`: a tip, where the side
    /// itself crosses the other surface, or where the arc leaves either surface's domain.
    fn end(&self, k: &Kernel, limit: f64, sign: f64, near: f64) -> Result<(f64, bool)> {
        let start = self.point.0;
        let foot = self.foot.get();
        let (mut good, mut bad, mut tip) = (start, None, false);
        for i in 1..=SIDE_STEPS {
            let w = start + (limit - start) * (f64::from(i) / f64::from(SIDE_STEPS));
            let h = self.height(k, w, self.value)?;
            if h.is_none_or(|h| h * sign <= 0.0) {
                bad = Some(w);
                tip = h.is_some();
                break;
            }
            good = w;
        }
        // (where the first point past the end is off the other surface's domain too, as beside its
        // seam, the tip can still lie before the domain's side)
        if let (Some(mut bad), true) = (bad, tip || self.joined) {
            loop {
                let mid = 0.5 * (good + bad);
                if mid == good || mid == bad {
                    break;
                }
                match self.height(k, mid, self.value)? {
                    Some(h) if h * sign > 0.0 => good = mid,
                    h => {
                        (bad, tip) = (mid, h.is_some());
                        if !tip && !self.joined {
                            break;
                        }
                    }
                }
            }
            if tip {
                self.foot.set(foot);
                return Ok((good, true));
            }
        }
        // the last place the arc itself has a point on both
        self.foot.set(foot);
        let (mut good, mut bad) = (start, limit);
        let mut held = foot;
        if self.across_from(k, limit, sign, near, held)?.is_some() {
            return Ok((limit, false));
        }
        for _ in 0..60 {
            let mid = 0.5 * (good + bad);
            if mid == good || mid == bad {
                break;
            }
            if self.across_from(k, mid, sign, near, held)?.is_some() {
                good = mid;
                held = self.foot.get();
            } else {
                bad = mid;
            }
        }
        self.foot.set(foot);
        Ok((good, false))
    }

    /// Whether the side comes to lie more than [`CLEAR_TOLERANCES`] off the other surface, on the
    /// side `sign` of it: a thin loop's tip can be cut off it by a seam a hair away, so what lies past
    /// the side's own ends counts too.
    fn is_clear_somewhere(&self, k: &Kernel, sign: f64) -> Result<bool> {
        let clear = CLEAR_TOLERANCES * self.si.this_approx_tol_3d;
        let (lo, hi) = self.along();
        let foot = self.foot.get();
        for limit in [lo, hi] {
            self.foot.set(foot);
            for i in 0..=SIDE_STEPS {
                let part = f64::from(i) / f64::from(SIDE_STEPS);
                let w = self.point.0 + (limit - self.point.0) * part;
                if self
                    .height(k, w, self.value)?
                    .is_some_and(|h| h * sign > clear)
                {
                    self.foot.set(foot);
                    return Ok(true);
                }
            }
        }
        self.foot.set(foot);
        Ok(false)
    }

    fn across_from(
        &self,
        k: &Kernel,
        w: f64,
        sign: f64,
        near: f64,
        foot: Point2,
    ) -> Result<Option<f64>> {
        self.foot.set(foot);
        self.across(k, w, sign, near)
    }

    /// The point on both surfaces at `w` along the side and `a` across.
    fn point_at(&self, k: &Kernel, w: f64, a: f64, cut: bool) -> Result<Option<TsectPnt>> {
        if self.height(k, w, a)?.is_none() {
            return Ok(None);
        }
        let mut foot = self.foot.get();
        if cut {
            foot = snapped_to_side(foot, self.si.domain(other(self.on)));
        }
        let own = self.uv(w, a);
        let uvs = match self.on {
            SrfIndex::First => [own, foot],
            SrfIndex::Second => [foot, own],
        };
        let mut p = TsectPnt::zeroed();
        match self.si.compute_point_values(k, uvs, &mut p, None, None) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
            Ok(()) => {}
        }
        let across = p
            .srf_norm(SrfIndex::First)
            .cross(p.srf_norm(SrfIndex::Second));
        let length = across.length();
        let crosses = length > 1e-13;
        if !crosses {
            return Ok(None);
        }
        p.point_type = IntersectionPointType::Crossing;
        p.curve_pv[1] = across / length;
        Ok(Some(p))
    }

    /// The arc, from tip to tip or to where it leaves a domain; `None` where it can't be
    /// followed or its tips turn too tightly.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of the drops onto the other surface.
    fn arc(&self, k: &Kernel) -> Result<Option<Vec<TsectPnt>>> {
        let (w, at) = self.point;
        let near = at - self.value;
        let Some(sign) = self.height(k, w, self.value)?.map(f64::signum) else {
            return Ok(None);
        };
        let (lo, hi) = self.along();
        let (w0, tip0) = self.end(k, lo, sign, near)?;
        let (w1, tip1) = self.end(k, hi, sign, near)?;
        let run = w1 - w0;
        // a smooth parameter at each tip, over 0..1. Where the arc is `round` it is the angle on a half
        // circle between two tips, and on a quarter of one about the end that is none
        let (centre, half, from, turn) = match (tip0, tip1) {
            (true, true) => (0.5 * (w0 + w1), 0.5 * run, 0.0, PI),
            (true, false) => (w1, run, 0.0, 0.5 * PI),
            (false, true) => (w0, run, 0.5 * PI, 0.5 * PI),
            (false, false) => (w0, run, 0.0, 0.0),
        };
        let round = if self.joined {
            tip0 || tip1
        } else {
            tip0 && tip1
        };
        let w_of = |t: f64| {
            if t <= 0.0 {
                w0
            } else if t >= 1.0 {
                w1
            } else if round {
                centre - half * det::cos(from + turn * t)
            } else if tip0 {
                w0 + run * (t * t)
            } else if tip1 {
                w0 + run * (1.0 - (1.0 - t) * (1.0 - t))
            } else {
                w0 + run * t
            }
        };
        // rays from the centre, scaled by how far across the arc lies there
        let foot = self.foot.get();
        let rays = if round {
            let Some(a) = self.across(k, centre, sign, near)? else {
                return Ok(None);
            };
            Some(a - self.value)
        } else {
            None
        };
        self.foot.set(foot);
        let last_across = Cell::new(near);
        let at_t = |t: f64| -> Result<Option<ArcPoint>> {
            if let Some(height) = rays {
                if t > 0.0 && t < 1.0 {
                    let angle = from + turn * t;
                    let (sin, cos) = (det::sin(angle), det::cos(angle));
                    let ray = |s: f64| (centre - half * cos * s, self.value + height * sin * s);
                    let Some(s) = self.root(k, ray, sign, 1.0, 1.2)? else {
                        return Ok(None);
                    };
                    let (w, a) = ray(s);
                    // past the end of the side, all points would be held at that end
                    if w < lo || w > hi {
                        return Ok(None);
                    }
                    return Ok(self.point_at(k, w, a, false)?.map(|p| (t, p)));
                }
            }
            let w = w_of(t);
            let end = t <= 0.0 || t >= 1.0;
            let tip = (t <= 0.0 && tip0) || (t >= 1.0 && tip1);
            let a = if tip {
                self.value
            } else {
                match self.across(k, w, sign, last_across.get())? {
                    Some(a) => {
                        last_across.set(0.5 * (a - self.value));
                        a
                    }
                    None => {
                        return Ok(None);
                    }
                }
            };
            Ok(self.point_at(k, w, a, end && !tip)?.map(|p| (t, p)))
        };

        // out from the point found both ways, so that each foot starts from the one beside it
        let start = {
            let mut i = 1;
            while i < SPANS - 1 && w_of(f64::from(i) / f64::from(SPANS)) < w {
                i += 1;
            }
            i
        };
        let mut down = Vec::new();
        for i in (0..start).rev() {
            let Some(p) = at_t(f64::from(i) / f64::from(SPANS))? else {
                return Ok(None);
            };
            down.push(p);
        }
        self.foot.set(foot);
        last_across.set(near);
        let mut points: Vec<ArcPoint> = down.into_iter().rev().collect();
        for i in start..=SPANS {
            let Some(p) = at_t(f64::from(i) / f64::from(SPANS))? else {
                return Ok(None);
            };
            points.push(p);
        }
        for (tip, ends) in [(tip0, [0, 1, 3]), (tip1, [SPANS, SPANS - 1, SPANS - 3])] {
            let ends = ends.map(|i| points.get(i as usize).map(|(_, p)| p));
            if tip && !self.tip_turns_wide_enough(k, ends)? {
                return Ok(None);
            }
        }

        // every tangent along the arc: the normals' cross product points one way all along a
        // crossing, and in the middle the points beside it tell which
        let half_way = points.len() / 2;
        let (Some((_, before)), Some((_, middle)), Some((_, after))) = (
            points.get(half_way.saturating_sub(1)),
            points.get(half_way),
            points.get(half_way + 1),
        ) else {
            return Ok(None);
        };
        let back = middle.curve_pv[1].dot(after.crv_pos() - before.crv_pos()) < 0.0;
        for (_, p) in &mut points {
            set_direction(p, back)?;
        }

        // halve the spans whose cubics stray
        let mut rest = points.into_iter();
        let Some(first) = rest.next() else {
            return Ok(None);
        };
        let mut done = vec![first];
        let mut waiting: Vec<ArcPoint> = rest.rev().collect();
        while let Some((t, mut p)) = waiting.pop() {
            let Some((t_last, last)) = done.last() else {
                return Ok(None);
            };
            p.curve_parameter = last.curve_parameter + p.crv_pos().distance(last.crv_pos());
            if self.si.span_keeps_accuracy(k, last, &p)? {
                done.push((t, p));
                continue;
            }
            if done.len() + waiting.len() > MOST_POINTS {
                return Ok(None);
            }
            self.foot.set(last.uv_pos(other(self.on)));
            let Some((t_mid, mut mid)) = at_t(0.5 * (t_last + t))? else {
                return Ok(None);
            };
            set_direction(&mut mid, back)?;
            waiting.push((t, p));
            waiting.push((t_mid, mid));
        }
        Ok(Some(done.into_iter().map(|(_, p)| p).collect()))
    }

    /// Whether the loop turns at a tip in at least [`TIP_TOLERANCES`] tolerances: `ends` are the tip
    /// and two points near it. There the loop is a parabola about a line parallel to the side, at
    /// `x` along the side `b` across it with `b^2 - 2 c b = 2 r x`: `c` is how far off the side that
    /// line lies, and `r` the radius it turns in. Both arcs beside a side find the same `r`, however
    /// the loop lies on it and wherever another side cuts the arcs, so both are kept or neither.
    fn tip_turns_wide_enough(&self, k: &Kernel, ends: [Option<&TsectPnt>; 3]) -> Result<bool> {
        let [Some(tip), Some(p1), Some(p2)] = ends else {
            return Ok(false);
        };
        let (w_tip, _) = self.place(tip);
        let off = |p: &TsectPnt| -> Result<(f64, f64)> {
            let (w, across) = self.across_at(k, p)?;
            let x = self.position(k, w, self.value)?.distance(tip.crv_pos());
            let outward = (w - w_tip) * (self.point.0 - w_tip) < 0.0;
            Ok((if outward { -x } else { x }, across))
        };
        let ((x1, b1), (x2, b2)) = (off(p1)?, off(p2)?);
        let radius = 0.5 * b1 * b2 * (b1 - b2) / (x1 * b2 - x2 * b1);
        Ok(radius >= TIP_TOLERANCES * self.si.this_approx_tol_3d)
    }

    /// The parameters of `p` on this surface along the side and across from it.
    fn place(&self, p: &TsectPnt) -> (f64, f64) {
        self.split(p.uv_pos(self.on))
    }

    /// The parts of `uv` along the side and across it.
    const fn split(&self, uv: Point2) -> (f64, f64) {
        if self.along_u {
            (uv.x, uv.y)
        } else {
            (uv.y, uv.x)
        }
    }

    /// Whether the span from `a` to `b` leaves the arc's side of the domain side by more than the
    /// tolerance. The arc itself never does.
    fn is_crossed_by(&self, k: &Kernel, a: &TsectPnt, b: &TsectPnt) -> Result<bool> {
        let step = a.crv_pos().distance(b.crv_pos());
        let span = HermiteCurve::from_2d(
            a.uv_pos(self.on),
            a.uv_deriv(self.on) * step,
            b.uv_pos(self.on),
            b.uv_deriv(self.on) * step,
            2,
        );
        for i in 1..16 {
            let p = span.evaluate_point(f64::from(i) / 16.0);
            let (w, across) = self.split(Point2::new(p.x, p.y));
            let past = across - self.value;
            if past * (self.point.1 - self.value) >= 0.0 {
                continue;
            }
            // as far on the arc's side, where the surface has a point
            let depth = self
                .position(k, w, self.value - past)?
                .distance(self.position(k, w, self.value)?);
            if depth > self.si.this_approx_tol_3d {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Where along the side `p` is, and how far off the side.
    fn across_at(&self, k: &Kernel, p: &TsectPnt) -> Result<(f64, f64)> {
        let (w, _) = self.place(p);
        let side = self.position(k, w, self.value)?;
        Ok((w, side.distance(p.crv_pos())))
    }

    /// The place `arc` is known by: half way along it, or where the crossing was found if there is
    /// none. (Not the arc's widest, which the first try takes: that can be its end, where a second
    /// side cuts it, and the next arc starts there.)
    fn place_of(&self, k: &Kernel, arc: &[TsectPnt]) -> Result<Place> {
        if !self.joined {
            let mut widest: Option<Place> = None;
            for p in arc {
                let (_, across) = self.across_at(k, p)?;
                if widest.is_none_or(|Place(_, most)| across > most) {
                    widest = Some(Place(p.crv_pos(), across));
                }
            }
            if let Some(widest) = widest {
                return Ok(widest);
            }
        }
        let half = 0.5 * arc.last().map_or(0.0, |p| p.curve_parameter);
        if let Some(p) = arc.iter().find(|p| p.curve_parameter >= half) {
            return Ok(Place(p.crv_pos(), self.across_at(k, p)?.1));
        }
        let (at, side) = (
            self.found_at(k)?,
            self.position(k, self.point.0, self.value)?,
        );
        Ok(Place(at, side.distance(at)))
    }
}

/// A point of a proved crossing, and how far off the domain side beside it it lies.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place(Point3, f64);

impl Place {
    /// Whether one of `curves` is the crossing, traced from a domain side: it passes the place by
    /// less than half as far as the side does. Such a trace keeps within the tolerance of
    /// both surfaces, which where they cross this flat can be hundreds of tolerances aside of the
    /// arc, so a test within a few tolerances does not know it.
    pub(super) fn is_on(
        self,
        k: &Kernel,
        curves: &[Curve],
        caches: &mut DropPointCaches,
    ) -> Result<bool> {
        let Self(at, across) = self;
        for (i, curve) in curves.iter().enumerate() {
            let drop = curve.drop_point_in(
                k,
                &curve.natural_interval(),
                at,
                None,
                0.5 * across,
                None,
                SolverOperation::Intersect,
                caches,
                i,
            )?;
            if drop.success && drop.distance < 0.5 * across {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// What a trace on probation shows.
pub(super) enum Found {
    /// No crossing that is proved, or one of the curves found already.
    Nothing,
    /// The arc of a crossing beside a domain side, and a place on it.
    Arc(Vec<TsectPnt>, Place),
    /// A place where the surfaces are proved to cross, with an arc that can't be followed.
    Lost(Place),
}

/// What the curve just traced shows, beside the `curves` found already, followed as the kernel's
/// mode has it ([`Kernel::with_side_pieces`]). Where the other mode would show another thing, that is
/// noted.
///
/// # Errors
///
/// A cancellation; every other failure proves nothing.
pub(super) fn find(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    curves: &[Curve],
    caches: &mut DropPointCaches,
) -> Result<Found> {
    let pieces = &k.caches.side_pieces;
    let found = find_as(k, si, curves, caches, pieces.are_joined())?;
    if pieces.wanted() && !pieces.are_joined() {
        let joined = find_as(k, si, curves, &mut DropPointCaches::default(), true);
        pieces.join(match (&found, joined) {
            (_, Err(e)) if e.is_cancelled() => return Err(e),
            // (this only asks: after a failure what the mode found stands)
            (_, Err(_)) | (Found::Nothing | Found::Lost(_), Ok(Found::Nothing)) => false,
            (Found::Arc(a, _), Ok(Found::Arc(b, _))) => {
                a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| a.crv_pos() != b.crv_pos())
            }
            _ => true,
        });
    }
    Ok(found)
}

/// [`find`], followed `joined` or not.
///
/// # Errors
///
/// A cancellation; every other failure proves nothing.
fn find_as(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    curves: &[Curve],
    caches: &mut DropPointCaches,
    joined: bool,
) -> Result<Found> {
    let mut look = || -> Result<Found> {
        let Some(side) = prove(k, si, joined)? else {
            return Ok(Found::Nothing);
        };
        if si.is_point_on_curve_cached(k, side.found_at(k)?, curves, None, caches)? {
            return Ok(Found::Nothing);
        }
        let arc = match side.arc(k) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) | Ok(None) => return Ok(Found::Lost(side.place_of(k, &[])?)),
            Ok(Some(arc)) => arc,
        };
        let place = side.place_of(k, &arc)?;
        Ok(if place.is_on(k, curves, caches)? {
            Found::Nothing
        } else {
            Found::Arc(arc, place)
        })
    };
    match look() {
        Err(e) if !e.is_unported_or_cancelled() => Ok(Found::Nothing),
        found => found,
    }
}

/// The root of `height` from `0` outward, between `0`, where it has to have the sign `sign`, and a
/// point where it does not. `reach` is about where the root lies, and `growth` how much farther each
/// try for the point beyond goes; a bracket as `narrow` as that is the root. `None` where no point beyond
/// is found, or, unless the tries go back `from_edges`, at the first where `height` has no value.
fn first_root(
    height: impl Fn(f64) -> Result<Option<f64>>,
    sign: f64,
    mut reach: f64,
    growth: f64,
    narrow: f64,
    from_edges: bool,
) -> Result<Option<f64>> {
    let (mut inside, mut h_in) = match height(0.0)? {
        Some(h) if h * sign > 0.0 => (0.0, h),
        _ => return Ok(None),
    };
    let (mut outside, mut edge) = (None, None);
    for _ in 0..40 {
        match height(reach)? {
            Some(h) if h * sign > 0.0 => {
                (inside, h_in) = (reach, h);
                reach = edge.map_or(reach * growth, |edge| 0.5 * (reach + edge));
            }
            Some(h) => {
                outside = Some((reach, h));
                break;
            }
            None if !from_edges => return Ok(None),
            // the try went past the edge of the other surface's domain: the root can lie before it
            None => {
                edge = Some(reach);
                reach = 0.5 * (inside + reach);
            }
        }
    }
    let Some((mut out, mut h_out)) = outside else {
        return Ok(None);
    };
    // regula falsi, the end that stays weighed half (Illinois)
    let mut stayed = 0;
    for _ in 0..80 {
        if h_out == 0.0 {
            return Ok(Some(out));
        }
        if (out - inside).abs() <= narrow {
            break;
        }
        let mut mid = inside + (out - inside) * (h_in / (h_in - h_out));
        let between = (mid - inside) * (mid - out) < 0.0;
        if !between {
            mid = 0.5 * (inside + out);
        }
        let Some(h) = height(mid)? else {
            return Ok(None);
        };
        if h * sign > 0.0 {
            (inside, h_in) = (mid, h);
            if stayed == 1 {
                h_out *= 0.5;
            }
            stayed = 1;
        } else {
            if h == 0.0 {
                return Ok(Some(mid));
            }
            (out, h_out) = (mid, h);
            if stayed == -1 {
                h_in *= 0.5;
            }
            stayed = -1;
        }
    }
    Ok(Some(0.5 * (inside + out)))
}

/// Whether the pair is one the tips of a thin loop are looked for in: two curved exact surfaces,
/// one of them a ball or a ring.
fn may_nearly_touch_along_a_side(si: &SurfaceIntersector<'_>) -> bool {
    let both = [si.surface(SrfIndex::First), si.surface(SrfIndex::Second)];
    !si.doing_self_intersection
        && both
            .iter()
            .all(|s| exact_kind(s) && !matches!(s.kind(), SurfaceKind::Plane(_)))
        && both
            .iter()
            .any(|s| matches!(s.kind(), SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)))
}

/// The start points that are exact roots. The curves that end in one share it, whether or not they
/// are arcs, so none of them is moved off it.
///
/// # Errors
///
/// None in practice: every start point is one of `si`'s points.
pub(crate) fn exact_starts(si: &SurfaceIntersector<'_>) -> Result<Vec<Point3>> {
    let mut exact = Vec::new();
    for &id in &si.start_points {
        let start = si.point(id)?;
        if start.deviation < EXACT * si.this_approx_tol_3d {
            exact.push(start.crv_pos());
        }
    }
    Ok(exact)
}

/// Whether `end` is one of the `shared` ends.
fn is_shared(si: &SurfaceIntersector<'_>, end: &TsectPnt, shared: &[Point3]) -> bool {
    let near = 1e-3 * si.this_approx_tol_3d;
    shared.iter().any(|p| p.distance(end.crv_pos()) <= near)
}

/// [`end_at_the_tips`] where the pieces a side cuts a crossing into are joined
/// ([`Kernel::with_side_pieces`]). Else the trace stays as it is, and where it would not it is noted.
/// A failure but a cancellation leaves it as it is too.
///
/// # Errors
///
/// A cancellation, and a trace that names a point that is none.
pub(crate) fn join_at_the_tips(
    k: &Kernel,
    si: &mut SurfaceIntersector<'_>,
    shared: &[Point3],
) -> Result<()> {
    let pieces = &k.caches.side_pieces;
    if !pieces.wanted() {
        return Ok(());
    }
    let traced = si.curve_points().to_vec();
    let kept = match end_at_the_tips(k, si, shared) {
        Err(e) if e.is_cancelled() || pieces.are_joined() && e.is_unported_or_cancelled() => {
            return Err(e);
        }
        Ok(kept) => kept,
        Err(_) => true,
    };
    if !pieces.join(!kept || si.curve_points() != traced) {
        si.curve_points = traced;
    } else if !kept {
        pieces.lose(samples(si)?);
    }
    Ok(())
}

/// Points along the curve just traced, by which a face tells whether it runs in it.
pub(super) fn samples(si: &SurfaceIntersector<'_>) -> Result<Vec<Point3>> {
    let pnts = si.curve_points();
    let ids = (1..8).filter_map(|eighths| pnts.get(pnts.len() * eighths / 8));
    ids.map(|id| Ok(si.point(*id)?.crv_pos())).collect()
}

/// Puts the arc over a domain side in the place of the curve just traced from a boundary, where it
/// is one and the trace ends more than the tolerance off the arc's ends: a trace is no surer near a
/// tip that starts at a boundary than one from inside, and the two arcs beside a side, each traced
/// on its own, ended up to 0.001 mm apart at a tip (#39711). An arc too small to be proved, cut off
/// a loop that is clear elsewhere, keeps its trace, with its ends moved to the tips. The `shared`
/// ends ([`exact_starts`]) stay.
///
/// `false` where the trace so ended would cross the side: the merge would cut it there, and the
/// loop be lost without an error.
///
/// # Errors
///
/// Those of the evaluations and of the drops onto the other surface.
fn end_at_the_tips(k: &Kernel, si: &mut SurfaceIntersector<'_>, shared: &[Point3]) -> Result<bool> {
    let ids = si.curve_points().to_vec();
    if si.curve_is_closed || ids.len() < 2 || !may_nearly_touch_along_a_side(si) {
        return Ok(true);
    }
    if let Some(arc) = arc_traced(k, si, &ids, shared)? {
        take_as_trace(si, arc);
        return Ok(true);
    }
    let mut kept = ids;
    for last in [false, true] {
        let end = if last { kept.last() } else { kept.first() };
        if end.is_none_or(|id| si.point(*id).is_ok_and(|end| is_shared(si, end, shared))) {
            continue;
        }
        let (tip, past) = match tip_near_end(k, si, &kept, last)? {
            NearTip::Nothing => continue,
            NearTip::Across => return Ok(false),
            NearTip::Tip(tip, past) => (tip, past),
        };
        let id = si.alloc_point(tip);
        if last {
            kept.truncate(kept.len().saturating_sub(past));
            kept.push(id);
        } else {
            kept = core::iter::once(id)
                .chain(kept.into_iter().skip(past))
                .collect();
        }
    }
    si.curve_points = kept;
    Ok(true)
}

/// The domain sides that the trace `ids` runs beside and comes back to at its first point, or its
/// `last`: each as a [`Side`] at the trace's points a quarter, half and three quarters along. It comes
/// back where its end lies as near the side, against such a point, as one tolerance is to the
/// [`CLEAR_TOLERANCES`] that a crossing worth joining leaves the side by.
fn sides_at_end<'a, 's>(
    si: &'a SurfaceIntersector<'s>,
    ids: &[TsectId],
    last: bool,
) -> Result<Vec<Side<'a, 's>>> {
    let mut found = Vec::new();
    let Some(&end) = (if last { ids.last() } else { ids.first() }) else {
        return Ok(found);
    };
    let end = si.point(end)?;
    for (on, used) in [SrfIndex::First, SrfIndex::Second]
        .into_iter()
        .zip(si.use_surface_edges)
    {
        let dom = si.domain(on);
        for (along_u, value) in [
            (false, dom.min().x),
            (false, dom.max().x),
            (true, dom.min().y),
            (true, dom.max().y),
        ] {
            if !used {
                continue;
            }
            let split = |p: Point2| if along_u { (p.x, p.y) } else { (p.y, p.x) };
            let (_, end_off) = split(end.uv_pos(on));
            for quarters in 1..4 {
                let Some(&id) = ids.get(ids.len() * quarters / 4) else {
                    continue;
                };
                let p = si.point(id)?;
                let at = split(p.uv_pos(on));
                if at.1 != value
                    && CLEAR_TOLERANCES * (end_off - value).abs() <= (at.1 - value).abs()
                {
                    found.push(Side {
                        si,
                        on,
                        along_u,
                        value,
                        point: at,
                        foot: Cell::new(p.uv_pos(other(on))),
                        joined: true,
                    });
                }
            }
        }
    }
    Ok(found)
}

/// How far from a tip a trace may end that keeps within the tolerance of both surfaces. Two surfaces
/// that meet at a small angle `a` both have such points up to `2 tol / a` from where they cross (the
/// corner of the two bands, `tol / sin(a / 2)`), and twice that where the angle at the trace's end is
/// half the tip's. Never more than a quarter of the trace's `length`: the points by which
/// [`sides_at_end`] reads it, a quarter of it in from its ends, are not to be cut off.
fn reach_at_tip(si: &SurfaceIntersector<'_>, tip: &TsectPnt, length: f64) -> f64 {
    min2(
        4.0 * si.this_approx_tol_3d / tip.tangent_plane_angle_rad.max(EFF_ZERO),
        0.25 * length,
    )
}

/// The arc over a domain side that the trace `ids` follows: proved beside it, and with its ends
/// where the trace's are.
fn arc_traced(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    ids: &[TsectId],
    shared: &[Point3],
) -> Result<Option<Vec<TsectPnt>>> {
    let (Some(&first), Some(&last)) = (ids.first(), ids.last()) else {
        return Ok(None);
    };
    let ends = [si.point(first)?, si.point(last)?];
    if ends.iter().all(|end| is_shared(si, end, shared)) {
        return Ok(None);
    }
    let tol = si.this_approx_tol_3d;
    for at_last in [false, true] {
        for side in sides_at_end(si, ids, at_last)? {
            if side.crossing_depth(k, CLEAR_TOLERANCES * tol)?.is_none() {
                continue;
            }
            let Some(mut arc) = side.arc(k)? else {
                continue;
            };
            let is_at = |p: Option<&TsectPnt>, end: &TsectPnt| {
                p.is_some_and(|p| p.crv_pos().distance(end.crv_pos()) <= tol)
            };
            let [start, stop] = ends;
            if (is_at(arc.first(), start) && is_at(arc.last(), stop))
                || (is_at(arc.first(), stop) && is_at(arc.last(), start))
            {
                return Ok(None);
            }
            let length = arc.last().map_or(0.0, |p| p.curve_parameter);
            let near = |p: Option<&TsectPnt>, end: &TsectPnt| {
                p.is_some_and(|p| {
                    let (_, off) = side.place(p);
                    let reach = if off == side.value {
                        reach_at_tip(si, p, length)
                    } else {
                        4.0 * tol
                    };
                    p.crv_pos().distance(end.crv_pos()) <= reach
                })
            };
            if near(arc.first(), ends[1]) && near(arc.last(), ends[0]) {
                arc.reverse();
                for p in &mut arc {
                    set_direction(p, true)?;
                }
                let mut length = 0.0;
                let mut before: Option<Point3> = None;
                for p in &mut arc {
                    length += before.map_or(0.0, |b| b.distance(p.crv_pos()));
                    before = Some(p.crv_pos());
                    p.curve_parameter = length;
                }
            } else if !(near(arc.first(), ends[0]) && near(arc.last(), ends[1])) {
                continue;
            }
            return Ok(Some(arc));
        }
    }
    Ok(None)
}

/// What lies by an end of a trace.
#[allow(clippy::large_enum_variant)] // one made per end of a trace, never stored
enum NearTip {
    /// No tip the end can be moved to.
    Nothing,
    /// The tip, and how many points of the trace, its end included, it takes the place of: a trace
    /// can run on past the tip.
    Tip(TsectPnt, usize),
    /// A tip, but the last span to it would cross the side short of it, as it can where the loop
    /// bulges past the tip.
    Across,
}

/// The tip by the end `last` (or first) of the trace `ids` of an arc that is not proved.
fn tip_near_end(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    ids: &[TsectId],
    last: bool,
) -> Result<NearTip> {
    let Some(&end) = (if last { ids.last() } else { ids.first() }) else {
        return Ok(NearTip::Nothing);
    };
    let end = si.point(end)?;
    let tol = si.this_approx_tol_3d;
    let mut length = 0.0;
    for (a, b) in ids.iter().zip(ids.iter().skip(1)) {
        length += si.point(*a)?.crv_pos().distance(si.point(*b)?.crv_pos());
    }
    for side in sides_at_end(si, ids, last)? {
        let (lo, hi) = side.along();
        let (w_end, off) = side.across_at(k, end)?;
        // an exact root beside the side is where another side, such as a seam, cuts the crossing
        if off > 1e-2 * tol && end.deviation < EXACT * tol {
            continue;
        }
        let limit = if w_end < side.point.0 { lo } else { hi };
        let near = side.point.1 - side.value;
        let Some(sign) = side.height(k, side.point.0, side.value)?.map(f64::signum) else {
            continue;
        };
        if !side.is_clear_somewhere(k, sign)? {
            continue;
        }
        let (w, true) = side.end(k, limit, sign, near)? else {
            continue;
        };
        let Some(mut tip) = side.point_at(k, w, side.value, false)? else {
            continue;
        };
        let moved = tip.crv_pos().distance(end.crv_pos());
        if moved <= tol || moved > reach_at_tip(si, &tip, length) {
            continue;
        }
        let back = tip.curve_pv[1].dot(end.curve_pv[1]) < 0.0;
        set_direction(&mut tip, back)?;
        tip.curve_parameter = end.curve_parameter;
        let outward = |id: &TsectId| -> Result<bool> {
            Ok((side.place(si.point(*id)?).0 - w) * (w - side.point.0) >= 0.0)
        };
        let mut past = 1;
        let from_end = |i: usize| {
            if last {
                ids.iter().nth_back(i)
            } else {
                ids.get(i)
            }
        };
        while let Some(id) = from_end(past) {
            if !outward(id)? {
                break;
            }
            past += 1;
        }
        let Some(next) = from_end(past) else {
            continue;
        };
        let next = si.point(*next)?;
        if past > 1 {
            tip.curve_parameter = next.curve_parameter
                + if last { 1.0 } else { -1.0 } * tip.crv_pos().distance(next.crv_pos());
            let keeps = if last {
                si.span_keeps_accuracy(k, next, &tip)?
            } else {
                si.span_keeps_accuracy(k, &tip, next)?
            };
            if !keeps {
                continue;
            }
        }
        let is_across = if last {
            side.is_crossed_by(k, next, &tip)?
        } else {
            side.is_crossed_by(k, &tip, next)?
        };
        return Ok(if is_across {
            NearTip::Across
        } else {
            NearTip::Tip(tip, past)
        });
    }
    Ok(NearTip::Nothing)
}

/// `uv` moved onto the side of `dom` it is at.
fn snapped_to_side(uv: Point2, dom: &Extent2d) -> Point2 {
    let snap = |x: f64, lo: f64, hi: f64| {
        let near = 1e-6 * (hi - lo);
        if (x - lo).abs() < near {
            lo
        } else if (hi - x).abs() < near {
            hi
        } else {
            x
        }
    };
    let (lo, hi) = (dom.min(), dom.max());
    Point2::new(snap(uv.x, lo.x, hi.x), snap(uv.y, lo.y, hi.y))
}

/// Turns the curve's direction at `p` round where `back`, and gives it on the surfaces too.
fn set_direction(p: &mut TsectPnt, back: bool) -> Result<()> {
    if back {
        p.curve_pv[1] = -p.curve_pv[1];
    }
    drop_crv_deriv(p)
}

/// Makes `points` the curve points of `si`, as a trace leaves them.
pub(super) fn take_as_trace(si: &mut SurfaceIntersector<'_>, points: Vec<TsectPnt>) {
    let ids: Vec<TsectId> = points.into_iter().map(|p| si.alloc_point(p)).collect();
    si.curve_points = ids;
    si.curve_is_closed = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The try outward that lands on the root itself, or a step between that does, is the root.
    #[test]
    fn a_root_landed_on_is_the_root() {
        for (reach, growth) in [(1.0, 2.0), (0.5, 2.0), (3.0, 2.0), (-1.0, 2.0), (0.7, 1.2)] {
            let root = if reach < 0.0 { -1.0 } else { 1.0 };
            let height = |x: f64| Ok(Some(0.01 * (1.0 - x * root)));
            let found = first_root(height, 1.0, reach, growth, 1e-15, true)
                .unwrap()
                .unwrap();
            assert!(
                (found - root).abs() < 1e-14,
                "{found} for {root} from {reach}"
            );
        }
    }

    /// A root just before where the height has no more values is found, whatever the first try.
    #[test]
    fn a_root_beside_the_edge_of_the_domain_is_found() {
        for (reach, growth) in [(1.4, 2.0), (0.7, 2.0), (90.0, 2.0), (0.9, 1.2)] {
            let height = |x: f64| Ok((x < 1.001).then_some(1.0 - x));
            let found = first_root(height, 1.0, reach, growth, 1e-15, true)
                .unwrap()
                .unwrap();
            assert!((found - 1.0).abs() < 1e-14, "{found} from {reach}");
        }
        let short = |x: f64| Ok((x < 0.9).then_some(1.0 - x));
        for from_edges in [false, true] {
            let found = first_root(short, 1.0, 0.5, 2.0, 1e-15, from_edges);
            assert!(found.unwrap().is_none());
        }
    }
}
