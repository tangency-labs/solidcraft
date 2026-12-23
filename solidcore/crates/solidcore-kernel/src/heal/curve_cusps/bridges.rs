//! Short bridges over the sharp places of an edge's curve and of its trims.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! **What for.** Two surfaces that all but touch along an edge cross where their own error says:
//! over an angle `a` between them, an error `h` moves the crossing sideways by `h / a`, which is
//! micrometres where `a` is a thousandth. The intersector follows it, so the edge's curve and both
//! its trims step sideways within micrometres of their length (#20595: a loft's side walls, which
//! run into its rounded corners at 0.1 to 1 degree). Such a curve is right within its tolerance and
//! turns on a radius under the floor of `SmBSplineCurve::Test #13` (a trim) or `#14` (the edge's
//! curve), and the body is refused.
//!
//! The refits of [`super`] fit the whole curve again, which a long edge with a step in it does not
//! follow within its tolerance. Here the curve is kept as it is but for a short stretch around each
//! sharp place, where one cubic piece takes over with the curve's own points and derivatives at
//! the stretch's ends. A sideways step `w` made over a length `l` turns on a radius of about
//! `l² / (6 w)`, so a stretch of a hundred tolerances is mostly enough.
//!
//! **The order.** The sharp trims alone, against the edge's curve as it is; where that finds
//! none, the edge's curve and all its trims together, over the same stretches: they carry on
//! from the same points at the same speed, so they stay together.
//!
//! **What is held.** Nothing is taken on trust. Every bridged curve passes all tests of its kind
//! and keeps its ends, and every trim's image is proved within the allowed gap of the edge's curve
//! over the whole edge, which holds the edge's curve as near to each of its faces' surfaces. The
//! gap allowed is the edge's own tolerance, or the caller's `most` where that is more; a trim
//! proved past the edge's tolerance raises it, and its two vertices', to the gap proved. No edge or
//! vertex is added.

use std::collections::BTreeSet;

use super::{
    check_bspline, failing_params_for_test, has_any_failure, prepared_curve_for_eval,
    replace_3d_curve_preserving_trims, validate_2d_uv_trim_candidate, HealedTrim, UvClamp, OP,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::p3::EdgeEnds;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::math::{CPoint, NOW};
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::surface::Surface;
use crate::topology::brep::validation::edge_ends;
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

/// The most tries at one reach, each with the sharp places the one before still had.
const MOST_TRIES: usize = 24;
/// How far the first stretch reaches either side of a sharp place, in the edge's tolerances.
const FIRST_REACH: f64 = 64.0;
/// How many times farther each next one reaches.
const WIDER: f64 = 4.0;
/// The farthest a stretch reaches, as a share of the edge's length.
const MOST_SHARE: f64 = 0.125;

/// Bridges the sharp places of `e`'s trims, and of its curve where it has any or where a trim
/// cannot be bridged beside it, within the edge's tolerance or `most` where that is more. The trims
/// made anew; empty where nothing is sharp or no bridge passes, and the body is then as it was.
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub(super) fn bridge_sharp_places(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    most: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<Vec<HealedTrim>> {
    let Some(sharp) = SharpEdge::read(k, b, e)? else {
        return Ok(Vec::new());
    };
    if sharp.places.is_empty() {
        if let Some(made) = sharp.trims_alone(k, b, most)? {
            return install(b, e, made);
        }
    }
    let Some((curve, made)) = sharp.together(k, b, most)? else {
        return Ok(Vec::new());
    };
    replace_3d_curve_preserving_trims(b, e, curve, env)?;
    install(b, e, made)
}

/// A trim of the edge.
struct Trim {
    holder: EdgeuseId,
    face: FaceId,
    surface: Surface,
    clamp: UvClamp,
    curve: BSplineCurve,
    /// Where it turns too sharply.
    places: Vec<f64>,
}

/// An edge that turns too sharply somewhere, in its curve or in a trim.
struct SharpEdge {
    e: EdgeId,
    tolerance: f64,
    ends: EdgeEnds,
    range: [f64; 2],
    /// The edge's curve, ready to be read.
    curve: Curve,
    /// Where the edge's curve itself turns too sharply.
    places: Vec<f64>,
    trims: Vec<Trim>,
    /// How far the stretches reach, nearest first, in the edge's parameter.
    reaches: Vec<f64>,
}

/// A trim bridged: whose it is, its curve and the gap proved for it.
type Bridged = (EdgeuseId, FaceId, (BSplineCurve, f64));

/// What a try over some stretches gave.
enum Tried<T> {
    Made(T),
    /// The curves still turn too sharply, here.
    StillSharp(Vec<f64>),
    Refused,
}

impl SharpEdge {
    /// `e` with its trims and their sharp places. `None` where nothing is sharp, and where a
    /// bridge is no answer: a trim that is no B-spline, or a curve that fails another test too.
    fn read(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<Self>> {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let curve = prepared_curve_for_eval(k, curve)?;
        let ivl = b.edge(e)?.interval;
        let tolerance = edge::tolerance(b, e)?;
        let length = curve.approximate_length(k, &ivl, 5, false)?.0;
        let per_mm = (ivl.max() - ivl.min()) / length;
        if !(length > 0.0 && per_mm.is_finite() && per_mm > 0.0) {
            return Ok(None);
        }
        let ends = edge_ends(k, b, e)?;
        let places = match own_curve(&curve) {
            Some(c) => sharp_places(k, c, e.index(), None, &ends)?,
            None => Some(Vec::new()),
        };
        let (Some(places), Some(trims)) = (places, trims_of(k, b, e, &ends)?) else {
            return Ok(None);
        };
        if places.is_empty() && trims.iter().all(|t| t.places.is_empty()) {
            return Ok(None);
        }
        let farther = std::iter::successors(Some(FIRST_REACH * tolerance), |r| Some(r * WIDER));
        Ok(Some(Self {
            e,
            tolerance,
            ends,
            range: [ivl.min(), ivl.max()],
            curve,
            places,
            trims,
            reaches: farther
                .take_while(|r| *r <= MOST_SHARE * length)
                .map(|r| r * per_mm)
                .collect(),
        }))
    }

    /// The sharp trims, each bridged against the edge's curve as it is; `None` where one of them
    /// cannot be.
    fn trims_alone(&self, k: &Kernel, b: &mut Brep, most: f64) -> Result<Option<Vec<Bridged>>> {
        let mut made = Vec::new();
        for t in self.trims.iter().filter(|t| !t.places.is_empty()) {
            let was = trim_same_parameter_gap_bound_within(
                k,
                &t.surface,
                &self.curve,
                &Curve::from(t.curve.clone()),
                self.range,
                1e-12,
                [self.tolerance, self.tolerance * 100.0],
                None,
            )?;
            // a trim that lay farther off already may stay as far off
            let was = was.filter(|g| g.is_finite()).unwrap_or(0.0);
            let allowed = self.tolerance.max(most).max(was);
            let bridge = self.over_stretches(k, t.places.clone(), |over| {
                self.bridged_trim(k, b, t, over, &self.curve, allowed)
            })?;
            let Some(bridge) = bridge else {
                return Ok(None);
            };
            made.push(bridge);
        }
        Ok(Some(made))
    }

    /// The edge's curve and all its trims, bridged over the same stretches; `None` where they
    /// cannot be, or where the edge's curve is no B-spline.
    fn together(
        &self,
        k: &Kernel,
        b: &mut Brep,
        most: f64,
    ) -> Result<Option<(Curve, Vec<Bridged>)>> {
        let Some(own) = own_curve(&self.curve) else {
            return Ok(None);
        };
        let allowed = self.tolerance.max(most);
        let of_trims = self.trims.iter().flat_map(|t| t.places.iter().copied());
        let places = self.places.iter().copied().chain(of_trims).collect();
        self.over_stretches(k, places, |over| {
            let Some(c) = bridged(k, own, self.range, over)? else {
                return Ok(Tried::Refused);
            };
            match sharp_places(k, &c, self.e.index(), None, &self.ends)? {
                Some(left) if left.is_empty() => {}
                Some(left) => return Ok(Tried::StillSharp(left)),
                None => return Ok(Tried::Refused),
            }
            let curve = Curve::from(c);
            let mut made = Vec::new();
            for t in &self.trims {
                match self.bridged_trim(k, b, t, over, &curve, allowed)? {
                    Tried::Made(bridge) => made.push(bridge),
                    Tried::StillSharp(left) => return Ok(Tried::StillSharp(left)),
                    Tried::Refused => return Ok(Tried::Refused),
                }
            }
            Ok(Tried::Made((curve, made)))
        })
    }

    /// `t` bridged over the stretches `over`, proved within `allowed` of `curve`.
    fn bridged_trim(
        &self,
        k: &Kernel,
        b: &mut Brep,
        t: &Trim,
        over: &[[f64; 2]],
        curve: &Curve,
        allowed: f64,
    ) -> Result<Tried<Bridged>> {
        let Some(c) = bridged(k, &t.curve, self.range, over)? else {
            return Ok(Tried::Refused);
        };
        match sharp_places(k, &c, t.holder.index(), Some(&t.surface), &self.ends)? {
            Some(left) if left.is_empty() => {}
            Some(left) => return Ok(Tried::StillSharp(left)),
            None => return Ok(Tried::Refused),
        }
        let proved = validate_2d_uv_trim_candidate(
            k, b, t.holder, &t.surface, curve, c, self.range, &t.clamp, allowed, &self.ends,
        )?;
        Ok(match proved {
            Some(proved) => Tried::Made((t.holder, t.face, proved)),
            None => Tried::Refused,
        })
    }

    /// The first bridge `attempt` makes over the stretches around `places`, the shortest first. A
    /// curve still sharp after a try is tried again at the same reach with those places taken in.
    fn over_stretches<T>(
        &self,
        k: &Kernel,
        mut places: Vec<f64>,
        mut attempt: impl FnMut(&[[f64; 2]]) -> Result<Tried<T>>,
    ) -> Result<Option<T>> {
        for &reach in &self.reaches {
            let mut over = stretches(&places, self.range, reach);
            for _ in 0..MOST_TRIES {
                k.check_cancelled(OP)?;
                match attempt(&over)? {
                    Tried::Made(made) => return Ok(Some(made)),
                    Tried::Refused => break,
                    Tried::StillSharp(left) => places.extend(left),
                }
                let wider = stretches(&places, self.range, reach);
                if wider == over {
                    break;
                }
                over = wider;
            }
        }
        Ok(None)
    }
}

/// The edge curve's own B-spline in space; `None` for a curve of another kind.
fn own_curve(curve: &Curve) -> Option<&BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(c) if c.dim() == 3 => Some(c),
        _ => None,
    }
}

/// The trims of `e`, one for each edge use that holds its own; `None` where one is no B-spline or
/// fails a test other than the turn's.
fn trims_of(k: &Kernel, b: &Brep, e: EdgeId, ends: &EdgeEnds) -> Result<Option<Vec<Trim>>> {
    let mut trims = Vec::new();
    let mut seen = BTreeSet::new();
    for eu in edge::edgeuses(b, e, None, None)? {
        let (Some(trim), Some(holder)) = eu1::uv_trim_curve(b, eu)? else {
            continue;
        };
        if !seen.insert(holder) {
            continue;
        }
        let (CurveKind::BSpline(curve), Some(face)) = (trim.kind(), eu1::face(b, holder)?) else {
            return Ok(None);
        };
        let surface = b.face(face)?.surface.as_ref();
        let Some(surface) = surface.map(Surface::clone_for_evaluation).transpose()? else {
            return Ok(None);
        };
        let Some(places) = sharp_places(k, curve, holder.index(), Some(&surface), ends)? else {
            return Ok(None);
        };
        trims.push(Trim {
            holder,
            face,
            clamp: UvClamp::from_surface(k, &surface)?,
            surface,
            curve: curve.clone(),
            places,
        });
    }
    Ok(Some(trims))
}

/// The parameters at which `c` turns too sharply: `SmBSplineCurve::Test #13` for a trim on
/// `surface`, `#14` for an edge's curve. `None` where it fails another test, which no bridge
/// is for.
fn sharp_places(
    k: &Kernel,
    c: &BSplineCurve,
    key: u32,
    surface: Option<&Surface>,
    ends: &EdgeEnds,
) -> Result<Option<Vec<f64>>> {
    let (ok, list) = check_bspline(k, c, ObjectKey(u64::from(key)), surface, Some(ends))?;
    if !has_any_failure(ok, &list) {
        return Ok(Some(Vec::new()));
    }
    let turn = if surface.is_some() { 13 } else { 14 };
    let places = failing_params_for_test(&list, turn);
    let mut failed = list.reports().iter().filter(|r| !r.ok && !r.is_warning());
    let only_turns = failed.all(|r| r.test_index == turn);
    Ok((only_turns && !places.is_empty()).then_some(places))
}

/// Puts the bridged trims on edge `e`'s uses, and raises the edge's tolerance and its vertices' to
/// the gap proved where that is more.
fn install(b: &mut Brep, e: EdgeId, made: Vec<Bridged>) -> Result<Vec<HealedTrim>> {
    let mut healed = Vec::new();
    for (holder, face, (curve, certified_gap)) in made {
        let new = eu1::UvTrimCurveArg::New(Box::new(Curve::from(curve)));
        eu1::set_uv_trim_curve(b, holder, new, 0.0, true, None)?;
        if certified_gap > b.edge(e)?.tolerance {
            b.edge_mut(e)?.tolerance = certified_gap;
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                let vertex = b.vertex_mut(v)?;
                vertex.tolerance = vertex.tolerance.max(certified_gap);
            }
        }
        healed.push(HealedTrim {
            edge: e,
            face,
            certified_gap,
        });
    }
    Ok(healed)
}

/// The stretches of `[t0, t1]` that reach `reach` either side of each of `places`, in order. One
/// that would leave less than `reach` of the curve beside an end of the edge or beside the next
/// stretch takes it in.
fn stretches(places: &[f64], [t0, t1]: [f64; 2], reach: f64) -> Vec<[f64; 2]> {
    let mut at = places.to_vec();
    at.sort_by(f64::total_cmp);
    let mut out: Vec<[f64; 2]> = Vec::new();
    for t in at {
        let from = if t - 2.0 * reach <= t0 { t0 } else { t - reach };
        let to = if t + 2.0 * reach >= t1 { t1 } else { t + reach };
        match out.last_mut() {
            Some([_, end]) if from <= *end + reach => *end = end.max(to),
            _ => out.push([from, to]),
        }
    }
    out
}

/// `c` over `[t0, t1]` with one cubic piece over each of `over` in its place: from its point and
/// derivative where the stretch starts to those where it ends. At an end of the edge, where the
/// sharp place may be the end itself, the derivative is the one that leaves the piece a parabola.
/// `None` where `c` cannot be cut or the pieces do not join.
fn bridged(
    k: &Kernel,
    c: &BSplineCurve,
    [t0, t1]: [f64; 2],
    over: &[[f64; 2]],
) -> Result<Option<BSplineCurve>> {
    // The point and derivative at `t` of the piece that ends there, or of the one that starts.
    let read = |t: f64, starting: bool| -> Result<Option<(Vec3, Vec3)>> {
        let v = c.evaluate(t, 1, starting, false)?;
        Ok(v.first().copied().zip(v.get(1).copied()))
    };
    let cut = |from: f64, to: f64| -> Result<Option<BSplineCurve>> {
        let mut kept = c.clone();
        let mut ivl = Extent1d::from_min_max(from, to);
        Ok(ignored(kept.trim(k, &mut ivl, TrimMode::Notify))?.map(|()| kept))
    };
    let mut parts = Vec::new();
    let mut from = t0;
    for &[start, end] in over {
        let mut start = start;
        if from < start {
            let Some(kept) = cut(from, start)? else {
                return Ok(None);
            };
            // the cut may take a knot beside it
            start = kept.natural_interval().max();
            parts.push(kept);
        }
        let (Some((p, dp)), Some((q, dq))) = (read(start, false)?, read(end, true)?) else {
            return Ok(None);
        };
        let straight = (q - p) / (end - start);
        let (dp, dq) = match (start <= t0, end >= t1) {
            (true, true) => (straight, straight),
            (true, false) => (straight * 2.0 - dq, dq),
            (false, true) => (dp, straight * 2.0 - dp),
            (false, false) => (dp, dq),
        };
        let third = (end - start) / 3.0;
        let points = [p, p + dp * third, q - dq * third, q];
        let points = points.map(|v| CPoint::new(v.x, v.y, v.z, NOW)).to_vec();
        let knots = vec![start, start, start, start, end, end, end, end];
        let Ok(piece) = NlCurve::new(points, 3, knots) else {
            return Ok(None);
        };
        parts.push(BSplineCurve::from_nurb(piece, c.dim(), false));
        from = end;
    }
    if from < t1 {
        let Some(kept) = cut(from, t1)? else {
            return Ok(None);
        };
        parts.push(kept);
    }
    Ok(BSplineCurve::create_by_joining(&mut parts, None).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Point2, Point3};
    use crate::topology::brep::p3::edit_brep;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    /// A 10 mm cube and its edges, with one of them stepping sideways as an intersection curve does
    /// where the error of one of its surfaces crosses it.
    struct Stepped {
        k: Kernel,
        b: Brep,
        e: EdgeId,
        /// The edge's uses that hold a trim of their own, each with its face.
        trims: Vec<(EdgeuseId, FaceId)>,
    }

    impl Stepped {
        fn cube() -> Self {
            let mut k = Kernel::default();
            let b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                10.0,
                10.0,
                10.0,
            )
            .unwrap();
            let e = b.edge_list()[0];
            let mut trims: Vec<(EdgeuseId, FaceId)> = Vec::new();
            for eu in edge::edgeuses(&b, e, None, None).unwrap() {
                let holder = eu1::uv_trim_curve(&b, eu).unwrap().1.unwrap();
                if trims.iter().all(|&(h, _)| h != holder) {
                    trims.push((holder, eu1::face(&b, holder).unwrap().unwrap()));
                }
            }
            assert_eq!(trims.len(), 2, "a trim on each side");
            Self { k, b, e, trims }
        }

        fn range(&self) -> [f64; 2] {
            let ivl = self.b.edge(self.e).unwrap().interval;
            [ivl.min(), ivl.max()]
        }

        fn point(&self, t: f64) -> Vec3 {
            let curve = self.b.edge(self.e).unwrap().curve.as_ref().unwrap();
            curve.evaluate_point(&self.k, t).unwrap()
        }

        fn uv(&self, side: usize, t: f64) -> Vec3 {
            let trim = eu1::uv_trim_curve(&self.b, self.trims[side].0).unwrap().0;
            trim.unwrap().evaluate_point(&self.k, t).unwrap()
        }

        /// The direction square to the edge that runs into the face on `side`, where its surface
        /// goes on (a trim is kept on the surface).
        fn along(&self, side: usize) -> Vec3 {
            let [t0, t1] = self.range();
            let [u, v] = self.axes(side);
            let edge = (self.point(t1) - self.point(t0)).unitize().unwrap();
            let along = edge.cross(u.cross(v)).unitize().unwrap();
            let middle = Vec3::new(5.0, 5.0, 5.0) - self.point(0.5 * (t0 + t1));
            if along.dot(middle) < 0.0 {
                -along
            } else {
                along
            }
        }

        /// What one unit of u and one of v are in space on the (flat) face on `side`.
        fn axes(&self, side: usize) -> [Vec3; 2] {
            let surface = self.b.face(self.trims[side].1).unwrap().surface.as_ref();
            let at = |u, v| {
                let p = surface.unwrap().evaluate_point(&self.k, Point2::new(u, v));
                p.unwrap()
            };
            [at(1.0, 0.0) - at(0.0, 0.0), at(0.0, 1.0) - at(0.0, 0.0)]
        }

        /// Steps the edge's curve off its line by `step` around the parameter `at`.
        fn step_edge(&mut self, at: f64, step: Vec3) {
            let c = stepped(|t| self.point(t), self.range(), at, step, 3);
            let e = self.e;
            edit_brep(&mut self.k, &mut self.b, |_, b, scope| {
                replace_3d_curve_preserving_trims(b, e, Curve::from(c), scope.env)
            })
            .unwrap();
        }

        /// Steps the trim on `side` by what `step` is on its face.
        fn step_trim(&mut self, side: usize, at: f64, step: Vec3) {
            let [u, v] = self.axes(side);
            let step = Vec3::new(
                step.dot(u) / u.length_squared(),
                step.dot(v) / v.length_squared(),
                0.0,
            );
            let c = stepped(|t| self.uv(side, t), self.range(), at, step, 2);
            let new = eu1::UvTrimCurveArg::New(Box::new(Curve::from(c)));
            let holder = self.trims[side].0;
            eu1::set_uv_trim_curve(&mut self.b, holder, new, 0.0, true, None).unwrap();
        }

        /// The tests the body fails.
        fn failed(&mut self) -> BTreeSet<u64> {
            let check = check_brep(&mut self.k, &mut self.b, CheckLevel::Level2).unwrap();
            check.failures().map(|r| r.test_index).collect()
        }

        fn tolerance(&self) -> f64 {
            edge::tolerance(&self.b, self.e).unwrap()
        }

        /// The farthest the image of the trim on `side` is from the edge's curve at 4001 places.
        fn off(&self, side: usize) -> f64 {
            let [t0, t1] = self.range();
            let surface = self.b.face(self.trims[side].1).unwrap().surface.as_ref();
            let at = |i: i32| {
                let t = t0 + (t1 - t0) * f64::from(i) / 4000.0;
                let uv = self.uv(side, t);
                let p = surface
                    .unwrap()
                    .evaluate_point(&self.k, Point2::new(uv.x, uv.y));
                p.unwrap().distance(self.point(t))
            };
            (0..=4000).map(at).fold(0.0, f64::max)
        }

        /// What healing must leave: the counts of faces, edges and vertices.
        fn counts(&self) -> [usize; 3] {
            let b = &self.b;
            [
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
            ]
        }
    }

    /// A cubic over `[t0, t1]` that follows `line`, steps off it by `step` within a hundredth of a
    /// thousandth of its length around `at`, and runs back to it by the far end.
    fn stepped(
        line: impl Fn(f64) -> Vec3,
        [t0, t1]: [f64; 2],
        at: f64,
        step: Vec3,
        dim: u64,
    ) -> BSplineCurve {
        let width = 1e-6 * (t1 - t0);
        let inner = [-2.0, -1.0, 0.0, 1.0, 2.0].map(|n| at + n * width);
        let knots = [&[t0; 4][..], &inner, &[t1; 4]].concat();
        let points = (0..9).map(|i| {
            let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
            let share = match i {
                0..=3 => 0.0,
                4 => 0.5,
                _ => (t1 - g) / (t1 - at),
            };
            let p = line(g) + step * share;
            CPoint::new(p.x, p.y, p.z, NOW)
        });
        let curve = NlCurve::new(points.collect(), 3, knots.clone()).unwrap();
        BSplineCurve::from_nurb(curve, dim, false)
    }

    fn heal(s: &mut Stepped, most: f64) -> super::super::CurveCuspHealed {
        edit_brep(&mut s.k, &mut s.b, |k, b, scope| {
            super::super::heal_trim_cusps(k, b, most, scope.env)
        })
        .unwrap()
    }

    /// The edge of two offset walls that all but touch (#20595): its curve and both its trims step
    /// sideways together, by less than the edge's tolerance, in its middle or within a few
    /// micrometres of its end. The check refuses the turn of each (#13 and #14). One cubic piece
    /// over each step mends all three: the body passes every test, keeps its faces, edges and
    /// vertices, its tolerance and the edge's ends, and away from the step the edge and its trims
    /// are where they were.
    ///
    /// The refit of the whole trim leaves the edge's own curve sharp (#14).
    #[test]
    fn an_edge_that_steps_sideways_with_its_trims_is_bridged() {
        for at in [0.5, 3e-6] {
            let mut s = Stepped::cube();
            let clean = s.failed();
            let [t0, t1] = s.range();
            let place = t0 + at * (t1 - t0);
            let step = (s.along(0) + s.along(1)) * (0.4 * s.tolerance());
            s.step_edge(place, step);
            s.step_trim(0, place, step);
            s.step_trim(1, place, step);
            let new: Vec<u64> = s.failed().difference(&clean).copied().collect();
            assert_eq!(new, [13, 14], "at {at}");

            let (counts, tolerance) = (s.counts(), s.tolerance());
            let read = |s: &Stepped, t: f64| [s.point(t), s.uv(0, t), s.uv(1, t)];
            let far = [t0, t0 + 0.3 * (t1 - t0), t0 + 0.7 * (t1 - t0), t1];
            let before = far.map(|t| read(&s, t));
            let healed = heal(&mut s, 0.0);
            assert_eq!(healed.healed_trims.len(), 2, "at {at}: {healed:?}");
            assert_eq!(s.failed(), clean, "at {at}");
            assert_eq!((s.counts(), s.tolerance()), (counts, tolerance), "at {at}");
            for (t, was) in far.into_iter().zip(before) {
                for (now, was) in read(&s, t).into_iter().zip(was) {
                    assert!(
                        now.distance(was) < 1e-14,
                        "at {at}, {t}: {now:?}, was {was:?}"
                    );
                }
            }
            for side in 0..2 {
                assert!(s.off(side) <= tolerance, "at {at}, side {side}");
            }
        }
    }

    /// A trim that steps beside a straight edge is bridged alone: the edge's curve and the trim on
    /// the other face stay the very curves they were.
    #[test]
    fn a_trim_that_steps_alone_leaves_its_edge_alone() {
        let mut s = Stepped::cube();
        let clean = s.failed();
        let [t0, t1] = s.range();
        let step = s.along(0) * (0.4 * s.tolerance());
        s.step_trim(0, 0.5 * (t0 + t1), step);
        let new: Vec<u64> = s.failed().difference(&clean).copied().collect();
        assert_eq!(new, [13]);

        let text = |s: &Stepped| {
            let other = eu1::uv_trim_curve(&s.b, s.trims[1].0).unwrap().0;
            let edge = s.b.edge(s.e).unwrap();
            format!("{:?} {other:?} {}", edge.curve, edge.tolerance)
        };
        let before = text(&s);
        let healed = heal(&mut s, 0.0);
        assert_eq!(healed.healed_trims.len(), 1, "{healed:?}");
        assert_eq!(s.failed(), clean);
        assert_eq!(text(&s), before);
        assert!(s.off(0) <= s.tolerance());
    }

    /// Where the trims step apart by more than the edge's tolerance, no bridge lies within it: the
    /// body is left as it was. Allowed a wider gap, the bridge is made, and the edge and its two
    /// vertices take the gap proved as their tolerance, which is no less than what the trims lie
    /// apart and no more than what was allowed. Every other edge and vertex keeps its own.
    #[test]
    fn a_step_wider_than_the_tolerance_needs_leave_to_raise_it() {
        let mut s = Stepped::cube();
        let clean = s.failed();
        let [t0, t1] = s.range();
        let (place, tolerance) = (0.5 * (t0 + t1), s.tolerance());
        let (small, wide) = (0.4 * tolerance, 5.0 * tolerance);
        let (a, b) = (s.along(0), s.along(1));
        s.step_edge(place, (a + b) * small);
        s.step_trim(0, place, a * wide);
        s.step_trim(1, place, b * small);
        assert!(s.failed().is_superset(&[13, 14].into()));

        let bridge = |s: &mut Stepped, most: f64| {
            let e = s.e;
            edit_brep(&mut s.k, &mut s.b, |k, b, scope| {
                bridge_sharp_places(k, b, e, most, scope.env)
            })
            .unwrap()
        };
        let widths = |s: &Stepped| {
            let of_edges =
                s.b.edge_list()
                    .iter()
                    .map(|&e| s.b.edge(e).unwrap().tolerance);
            let of_vertices = s.b.vertex_list().iter();
            let of_vertices = of_vertices.map(|&v| s.b.vertex(v).unwrap().tolerance);
            of_edges.chain(of_vertices).collect::<Vec<f64>>()
        };
        let text = |s: &Stepped| format!("{:?} {:?}", s.b.edge(s.e).unwrap().curve, widths(s));
        let before = (text(&s), widths(&s));
        assert!(bridge(&mut s, 0.0).is_empty());
        assert_eq!(text(&s), before.0);

        let most = 64.0 * tolerance;
        let made = bridge(&mut s, most);
        assert_eq!(made.len(), 2);
        let proved = made.iter().fold(0.0_f64, |m, h| m.max(h.certified_gap));
        assert!((0.9 * wide..=most).contains(&proved), "{proved}");
        assert_eq!(s.b.edge(s.e).unwrap().tolerance, proved);
        assert!(s.off(0).max(s.off(1)) <= proved);
        let wider = widths(&s)
            .into_iter()
            .zip(before.1)
            .filter(|(now, was)| now != was);
        let wider: Vec<f64> = wider.map(|(now, _)| now).collect();
        assert_eq!(wider, [proved; 3], "the edge and its two vertices");
        assert_eq!(s.failed(), clean);
    }

    /// The stretches reach the same way either side of each place and run in order. One that would
    /// leave less than its reach of the curve beside an end, or beside the next one, takes it in,
    /// so no piece of the old curve is left too short to join.
    #[test]
    fn stretches_take_in_what_would_be_left_too_short() {
        let over = |places: &[f64], reach| stretches(places, [0.0, 10.0], reach);
        assert_eq!(over(&[5.0, 2.0], 0.5), [[1.5, 2.5], [4.5, 5.5]]);
        assert_eq!(over(&[2.0, 3.25], 0.5), [[1.5, 3.75]]);
        assert_eq!(over(&[0.0], 0.5), [[0.0, 0.5]]);
        assert_eq!(over(&[0.75, 9.25], 0.5), [[0.0, 1.25], [8.75, 10.0]]);
        assert_eq!(over(&[5.0], 2.5), [[0.0, 10.0]]);
    }
}
