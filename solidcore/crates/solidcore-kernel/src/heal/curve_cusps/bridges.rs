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
//! Where such a step reaches the border of a surface, the projection onto it keeps the trim inside
//! by turning its tangent along the border on one side of a knot, and the trim kinks there
//! (`Test #7`) though the edge's curve runs on smoothly. One edge can have both: a kink in one of its
//! trims, a turn too sharp in the other. A kink of the edge's own curve (`Test #8`) is a corner the
//! edge was given, and no bridge is made over it.
//!
//! The refits of [`super`] fit the whole curve again, which a long edge with a step in it does not
//! follow within its tolerance. Here the curve is kept as it is but for a short stretch around each
//! sharp place, where one cubic piece takes over with the curve's own points and derivatives at
//! the stretch's ends. A sideways step `w` made over a length `l` turns on a radius of about
//! `l² / (6 w)`, so a stretch of a hundred tolerances is mostly enough.
//!
//! **What is bridged.** Where the edge's own curve is smooth, its sharp trims alone, each against
//! that curve. Where the curve is sharp too, the curve and all the trims together, over the same
//! stretches: they carry on from the same points at the same speed, so they stay together. Of the
//! stretches tried, the one whose bridge is proved nearest is taken, the first within the edge's
//! tolerance.
//!
//! **What is held.** Nothing is taken on trust. Every bridged curve passes all tests of its kind
//! and keeps its ends, and every trim's image is proved within the allowed gap of the edge's curve
//! over the whole edge, which holds the edge's curve as near to each of its faces' surfaces. The
//! gap allowed is the edge's own tolerance, or what the caller's [`Growth`] lets it grow to: a
//! trim proved past the edge's tolerance raises it, and its two vertices', to the gap proved, once
//! the caller has answered that nothing else of the body lies within that. No edge or vertex is
//! added.

use std::collections::BTreeSet;

use super::{
    check_bspline, failing_params_for_test, has_any_failure, prepared_curve_for_eval,
    replace_3d_curve_preserving_trims, sound_uv_trim, Growth, HealedTrim, UvClamp, OP,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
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
/// The most reaches tried: from any tolerance an edge has, far fewer come to [`MOST_SHARE`].
const MOST_REACHES: usize = 64;
/// How finely a bridge's gap is bounded, as a share of the edge's tolerance: the bound is what the
/// tolerance is raised to.
const GAP_FLOOR: f64 = 1e-3;
/// How many times its own tolerance an edge may take with the caller's leave, where that is more
/// than [`Growth::most`]: an edge that came with a wider tolerance than the body's is given as many
/// of its own as the shell gives an ordinary one of the body's.
const MOST_GROWTH: f64 = 64.0;

/// Bridges the sharp places of `e`'s trims, and of its curve where that is sharp too, within the
/// edge's tolerance or what `growth` lets it grow to. The trims made anew; empty where no trim is
/// sharp or no bridge passes, and the body is then as it was.
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub(super) fn bridge_sharp_places(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    growth: Option<&mut Growth<'_>>,
    env: &mut NotifyEnv<'_>,
) -> Result<Vec<HealedTrim>> {
    let ends = edge_ends(k, b, e)?;
    let Some(trims) = trims_of(k, b, e, &ends)? else {
        return Ok(Vec::new());
    };
    if trims.of_splines.iter().all(|t| t.places.is_empty()) {
        return Ok(Vec::new());
    }
    let Some(sharp) = SharpEdge::read(k, b, e, trims, ends)? else {
        return Ok(Vec::new());
    };
    let leave = growth.as_ref().map(|g| g.most);
    let most = leave.map_or(0.0, |most| most.max(MOST_GROWTH * sharp.tolerance));
    let bridge = if sharp.places.is_empty() {
        sharp.trims_alone(k, b, most)?.map(|made| (None, made))
    } else {
        let together = sharp.together(k, b, most)?;
        together.map(|(curve, made)| (Some(curve), made))
    };
    let Some((curve, made)) = bridge else {
        return Ok(Vec::new());
    };
    let gap = made.iter().fold(0.0_f64, |m, t| m.max(t.gap));
    if gap > sharp.tolerance {
        let on = curve.as_ref().unwrap_or(&sharp.curve);
        let clear = match growth {
            Some(growth) => (growth.clear)(k, b, e, on, gap)?,
            None => false,
        };
        if !clear {
            return Ok(Vec::new());
        }
    }
    if let Some(curve) = curve {
        replace_3d_curve_preserving_trims(b, e, curve, env)?;
    }
    install(b, e, made, gap)
}

/// A trim of the edge.
struct Trim {
    holder: EdgeuseId,
    face: FaceId,
    surface: Surface,
    clamp: UvClamp,
    curve: BSplineCurve,
    /// Where it turns too sharply or kinks.
    places: Vec<f64>,
}

/// The trims of an edge, one for each edge use that holds its own.
struct Trims {
    /// Those that are B-splines.
    of_splines: Vec<Trim>,
    /// Whether that is all of them. One of another kind (a line, a conic) turns nowhere too sharply
    /// and stands as it is beside the edge's own curve, but it cannot follow a bridge of that curve.
    /// Nor is a bridge of that curve proved on a face whose trim is missing.
    all: bool,
}

/// An edge with a trim that turns too sharply or kinks somewhere.
struct SharpEdge {
    e: EdgeId,
    tolerance: f64,
    ends: EdgeEnds,
    range: [f64; 2],
    /// The edge's curve, ready to be read.
    curve: Curve,
    /// Where the edge's curve itself turns too sharply.
    places: Vec<f64>,
    trims: Trims,
    /// How far the stretches reach, nearest first, in the edge's parameter.
    reaches: Vec<f64>,
}

/// A trim bridged.
struct Bridged {
    holder: EdgeuseId,
    face: FaceId,
    curve: BSplineCurve,
    /// How far its image is proved to be from the edge's curve at most.
    gap: f64,
}

/// What a try over some stretches gave.
enum Tried<T> {
    /// A bridge, and the gap proved for it.
    Made(T, f64),
    /// The curves still turn too sharply, here.
    StillSharp(Vec<f64>),
    Refused,
}

/// How far the stretches reach either side of a sharp place, one try after the other, on an edge of
/// `length` with `tolerance`: none from a tolerance of zero or less, which no factor widens, and
/// [`MOST_REACHES`] at most.
fn reaches(tolerance: f64, length: f64) -> impl Iterator<Item = f64> {
    let first = (tolerance > 0.0).then_some(FIRST_REACH * tolerance);
    std::iter::successors(first, |r| Some(r * WIDER))
        .take_while(move |r| *r <= MOST_SHARE * length)
        .take(MOST_REACHES)
}

impl SharpEdge {
    /// `e` with its `trims`. `None` where a bridge is no answer: the edge's curve fails a test
    /// other than the turn's, or has no length or tolerance to measure the stretches by.
    fn read(
        k: &Kernel,
        b: &mut Brep,
        e: EdgeId,
        trims: Trims,
        ends: EdgeEnds,
    ) -> Result<Option<Self>> {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let curve = prepared_curve_for_eval(k, curve)?;
        let ivl = b.edge(e)?.interval;
        let tolerance = edge::tolerance(b, e)?;
        let length = curve.approximate_length(k, &ivl, 5, false)?.0;
        let per_mm = (ivl.max() - ivl.min()) / length;
        let measured = length > 0.0 && per_mm.is_finite() && per_mm > 0.0;
        if !(measured && tolerance.is_finite() && tolerance > 0.0) {
            return Ok(None);
        }
        let places = match own_curve(&curve) {
            Some(c) => sharp_places(k, c, e.index(), None, &ends)?,
            None => Some(Vec::new()),
        };
        let Some(places) = places else {
            return Ok(None);
        };
        Ok(Some(Self {
            e,
            tolerance,
            ends,
            range: [ivl.min(), ivl.max()],
            curve,
            places,
            trims,
            reaches: reaches(tolerance, length).map(|r| r * per_mm).collect(),
        }))
    }

    /// The sharp trims, each bridged against the edge's curve as it is, by a gap of at most the
    /// edge's tolerance, or `most` where that is more; `None` where one of them cannot be.
    fn trims_alone(&self, k: &Kernel, b: &mut Brep, most: f64) -> Result<Option<Vec<Bridged>>> {
        let mut made = Vec::new();
        let sharp = self
            .trims
            .of_splines
            .iter()
            .filter(|t| !t.places.is_empty());
        for t in sharp {
            let bridge = self.over_stretches(k, t.places.clone(), |over| {
                self.bridged_trim(k, b, t, over, &self.curve, most)
            })?;
            let Some(bridge) = bridge else {
                return Ok(None);
            };
            made.push(bridge);
        }
        Ok(Some(made))
    }

    /// The edge's curve and all its trims, bridged over the same stretches; `None` where they
    /// cannot be, or where the edge's curve or one of its trims is no B-spline.
    fn together(
        &self,
        k: &Kernel,
        b: &mut Brep,
        most: f64,
    ) -> Result<Option<(Curve, Vec<Bridged>)>> {
        let Some(own) = own_curve(&self.curve).filter(|_| self.trims.all) else {
            return Ok(None);
        };
        let trims = &self.trims.of_splines;
        let of_trims = trims.iter().flat_map(|t| t.places.iter().copied());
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
            let (mut made, mut widest) = (Vec::new(), 0.0_f64);
            for t in trims {
                match self.bridged_trim(k, b, t, over, &curve, most)? {
                    Tried::Made(bridge, gap) => {
                        made.push(bridge);
                        widest = widest.max(gap);
                    }
                    Tried::StillSharp(left) => return Ok(Tried::StillSharp(left)),
                    Tried::Refused => return Ok(Tried::Refused),
                }
            }
            Ok(Tried::Made((curve, made), widest))
        })
    }

    /// `t` bridged over the stretches `over`, proved within the edge's tolerance of `curve`, or
    /// within `most` where that is more.
    fn bridged_trim(
        &self,
        k: &Kernel,
        b: &mut Brep,
        t: &Trim,
        over: &[[f64; 2]],
        curve: &Curve,
        most: f64,
    ) -> Result<Tried<Bridged>> {
        let Some(c) = bridged(k, &t.curve, self.range, over)? else {
            return Ok(Tried::Refused);
        };
        match sharp_places(k, &c, t.holder.index(), Some(&t.surface), &self.ends)? {
            Some(left) if left.is_empty() => {}
            Some(left) => return Ok(Tried::StillSharp(left)),
            None => return Ok(Tried::Refused),
        }
        let sound = sound_uv_trim(k, b, t.holder, &t.surface, c, &t.clamp, &self.ends)?;
        let Some(c) = sound else {
            return Ok(Tried::Refused);
        };
        let allowed = self.tolerance.max(most);
        let gap = trim_same_parameter_gap_bound_within(
            k,
            &t.surface,
            curve,
            &Curve::from(c.clone()),
            self.range,
            GAP_FLOOR * self.tolerance,
            [self.tolerance, allowed],
            None,
        )?;
        Ok(match gap {
            Some(gap) if gap <= allowed => {
                let (holder, face) = (t.holder, t.face);
                let bridge = Bridged {
                    holder,
                    face,
                    curve: c,
                    gap,
                };
                Tried::Made(bridge, gap)
            }
            _ => Tried::Refused,
        })
    }

    /// Of the bridges `attempt` makes over the stretches around `places`, the shortest first, the
    /// first whose gap is within the edge's tolerance, or else the one with the least. A curve
    /// still sharp after a try is tried again at the same reach with those places taken in.
    fn over_stretches<T>(
        &self,
        k: &Kernel,
        mut places: Vec<f64>,
        mut attempt: impl FnMut(&[[f64; 2]]) -> Result<Tried<T>>,
    ) -> Result<Option<T>> {
        let mut best: Option<(T, f64)> = None;
        for &reach in &self.reaches {
            let mut over = stretches(&places, self.range, reach);
            for _ in 0..MOST_TRIES {
                k.check_cancelled(OP)?;
                match attempt(&over)? {
                    Tried::Made(made, gap) if gap <= self.tolerance => return Ok(Some(made)),
                    Tried::Made(made, gap) => {
                        if best.as_ref().is_none_or(|(_, least)| gap < *least) {
                            best = Some((made, gap));
                        }
                        break;
                    }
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
        Ok(best.map(|(made, _)| made))
    }
}

/// The edge curve's own B-spline in space; `None` for a curve of another kind.
fn own_curve(curve: &Curve) -> Option<&BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(c) if c.dim() == 3 => Some(c),
        _ => None,
    }
}

/// The trims of `e`; `None` where one fails a test other than the turn's.
///
/// A bridge is proved near the face's net, also where that net is fitted to an offset: the gap of the
/// trim it takes the place of, and the tolerance of its edge, are stated to the same net, and how far
/// the net is from the offset is the face's own bound, the same with either trim. Left out there, the
/// walls of #20595's loft at 4.05, 4.3 and 5 mm are refused again
/// (`a_lofted_shell_whose_edge_steps_sideways_builds`,
/// `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`).
fn trims_of(k: &Kernel, b: &Brep, e: EdgeId, ends: &EdgeEnds) -> Result<Option<Trims>> {
    let mut trims = Trims {
        of_splines: Vec::new(),
        all: true,
    };
    let mut seen = BTreeSet::new();
    for eu in edge::edgeuses(b, e, None, None)? {
        let (Some(trim), Some(holder)) = eu1::uv_trim_curve(b, eu)? else {
            // no gap would be proved on this side: the edge's own curve stays (#35649 review)
            trims.all = false;
            continue;
        };
        if !seen.insert(holder) {
            continue;
        }
        let CurveKind::BSpline(curve) = trim.kind() else {
            trims.all = false;
            continue;
        };
        let Some(face) = eu1::face(b, holder)? else {
            return Ok(None);
        };
        let surface = b.face(face)?.surface.as_ref();
        let Some(surface) = surface.map(Surface::clone_for_evaluation).transpose()? else {
            return Ok(None);
        };
        let Some(places) = sharp_places(k, curve, holder.index(), Some(&surface), ends)? else {
            return Ok(None);
        };
        trims.of_splines.push(Trim {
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
/// `surface`, or `#7` where it kinks at a knot; `#14` for an edge's curve. `None` where it fails
/// another test, which no bridge is for.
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
    let turns: &[u64] = if surface.is_some() { &[13, 7] } else { &[14] };
    let places = turns
        .iter()
        .flat_map(|&test| failing_params_for_test(&list, test));
    let places: Vec<f64> = places.collect();
    let mut failed = list.reports().iter().filter(|r| !r.ok && !r.is_warning());
    let only_turns = failed.all(|r| turns.contains(&r.test_index));
    Ok((only_turns && !places.is_empty()).then_some(places))
}

/// Puts the bridged trims on edge `e`'s uses, and raises the edge's tolerance and its vertices' to
/// `gap`, the most proved for one of them, where that is more.
fn install(b: &mut Brep, e: EdgeId, made: Vec<Bridged>, gap: f64) -> Result<Vec<HealedTrim>> {
    let mut healed = Vec::new();
    for t in made {
        let new = eu1::UvTrimCurveArg::New(Box::new(Curve::from(t.curve)));
        eu1::set_uv_trim_curve(b, t.holder, new, 0.0, true, None)?;
        healed.push(HealedTrim {
            edge: e,
            face: t.face,
            certified_gap: t.gap,
        });
    }
    if gap > b.edge(e)?.tolerance {
        b.edge_mut(e)?.tolerance = gap;
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            let vertex = b.vertex_mut(v)?;
            vertex.tolerance = vertex.tolerance.max(gap);
        }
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
/// `None` where `c` cannot be cut or the pieces do not join, and where they join over more or less
/// than `[t0, t1]`: a cut may take a knot beside its place, and the pieces after a bridge are then
/// moved along to its end. The proof of the gap reads `[t0, t1]` alone (#35649 review,
/// `a_bridge_that_ends_beside_a_knot_keeps_the_interval`).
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
    let joined = BSplineCurve::create_by_joining(&mut parts, None).ok();
    // (in proportion to a short interval: on one of 1e-6 that much of the parameter is a tolerance of
    // the model, which the proof did not read, #39522 review)
    let zero = EFF_ZERO * (t1 - t0).min(1.0);
    let zero = zero.max(4.0 * f64::EPSILON * t0.abs().max(t1.abs()));
    Ok(joined.filter(|joined| {
        let ivl = joined.natural_interval();
        (ivl.min() - t0).abs() <= zero && (ivl.max() - t1).abs() <= zero
    }))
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
            self.shape_edge(stepped, at, step);
        }

        /// Steps the trim on `side` by what `step` is on its face.
        fn step_trim(&mut self, side: usize, at: f64, step: Vec3) {
            self.shape_trim(stepped, side, at, step);
        }

        /// Gives the edge a curve that leaves its line by `step` around the parameter `at`.
        fn shape_edge(&mut self, shape: Shape, at: f64, step: Vec3) {
            let c = shape(&|t| self.point(t), self.range(), at, step, 3);
            let e = self.e;
            edit_brep(&mut self.k, &mut self.b, |_, b, scope| {
                replace_3d_curve_preserving_trims(b, e, Curve::from(c), scope.env)
            })
            .unwrap();
        }

        /// Gives the trim on `side` one that leaves its line by what `step` is on its face.
        fn shape_trim(&mut self, shape: Shape, side: usize, at: f64, step: Vec3) {
            let [u, v] = self.axes(side);
            let step = Vec3::new(
                step.dot(u) / u.length_squared(),
                step.dot(v) / v.length_squared(),
                0.0,
            );
            let c = shape(&|t| self.uv(side, t), self.range(), at, step, 2);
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

    /// A curve of so many dimensions over an interval that follows a line but for a step off it
    /// around a parameter.
    type Shape = fn(&dyn Fn(f64) -> Vec3, [f64; 2], f64, Vec3, u64) -> BSplineCurve;

    /// A cubic over `[t0, t1]` that follows `line`, steps off it by `step` within a hundredth of a
    /// thousandth of its length around `at`, and runs back to it by the far end.
    fn stepped(
        line: &dyn Fn(f64) -> Vec3,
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

    /// A cubic over `[t0, t1]` that follows `line` to a knot at `at`, leaves it there at a corner,
    /// its first handle moved by `step`, and is back on it within two hundredths of a thousandth of
    /// its length: as a trim is left whose tangent is laid along a surface's border on one side of a
    /// knot.
    fn kinked(
        line: &dyn Fn(f64) -> Vec3,
        [t0, t1]: [f64; 2],
        at: f64,
        step: Vec3,
        dim: u64,
    ) -> BSplineCurve {
        let back = at + 2e-5 * (t1 - t0);
        let knots = [&[t0; 4][..], &[at; 3], &[back; 3], &[t1; 4]].concat();
        let points = (0..10).map(|i| {
            let on = line((knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0);
            let p = if i == 4 { on + step } else { on };
            CPoint::new(p.x, p.y, p.z, NOW)
        });
        let curve = NlCurve::new(points.collect(), 3, knots.clone()).unwrap();
        BSplineCurve::from_nurb(curve, dim, false)
    }

    /// The healing with no leave to raise a tolerance.
    fn heal(s: &mut Stepped) -> Vec<HealedTrim> {
        edit_brep(&mut s.k, &mut s.b, |k, b, scope| {
            super::super::heal_trim_cusps(k, b, None, scope.env)
        })
        .unwrap()
    }

    /// The healing with leave to raise a tolerance to `most` where `clear` says so, and the
    /// tolerances it asked for.
    fn heal_within(s: &mut Stepped, most: f64, clear: bool) -> (Vec<HealedTrim>, Vec<f64>) {
        let mut asked = Vec::new();
        let mut may = |_: &Kernel, _: &Brep, _: EdgeId, _: &Curve, r: f64| {
            asked.push(r);
            Ok(clear)
        };
        let healed = edit_brep(&mut s.k, &mut s.b, |k, b, scope| {
            let growth = Growth {
                most,
                clear: &mut may,
            };
            super::super::heal_trim_cusps(k, b, Some(growth), scope.env)
        });
        (healed.unwrap(), asked)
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
            let healed = heal(&mut s);
            assert_eq!(healed.len(), 2, "at {at}: {healed:?}");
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

    /// #35649 (review): a bridge that ends just past a knot. The cut of what comes after it takes the
    /// knot, and joined to the bridge it reached past the end of the edge by as much: the proof of the
    /// gap, over the edge's interval, did not read that far. Such a bridge is refused, and one that
    /// ends clear of the knot, or on it, is made. On an edge of a short interval the same share of it
    /// is kept (#39522 review).
    #[test]
    fn a_bridge_that_ends_beside_a_knot_keeps_the_interval() {
        for long in [1.0, 1e-6] {
            bridges_beside_a_knot(long);
        }
    }

    fn bridges_beside_a_knot(long: f64) {
        let k = Kernel::default();
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let points = (0..5).map(|i| {
            let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
            CPoint::new(10.0 * g, g * g, 0.0, NOW)
        });
        let points = points.collect();
        let c = NlCurve::new(points, 3, knots.map(|t| t * long).to_vec()).unwrap();
        let c = BSplineCurve::from_nurb(c, 3, false);
        let made = |end: f64| bridged(&k, &c, [0.0, long], &[[0.3 * long, end * long]]).unwrap();
        for end in [0.5, 0.6] {
            assert!(made(end).is_some(), "a bridge to {end} of {long:e}");
        }
        for past in [1e-7, 1e-8, 1e-9, 1e-10, 1e-11, 1e-12, 1e-13, 1e-14, 1e-15] {
            let end = 0.5 + past;
            if let Some(joined) = made(end) {
                let ivl = joined.natural_interval();
                let off = ivl.min().abs().max((ivl.max() - long).abs()) / long;
                assert!(
                    off <= 1.01e-12,
                    "a bridge to {end} of {long:e}: past the edge by {off:e} of it"
                );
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
        let healed = heal(&mut s);
        assert_eq!(healed.len(), 1, "{healed:?}");
        assert_eq!(s.failed(), clean);
        assert_eq!(text(&s), before);
        assert!(s.off(0) <= s.tolerance());
    }

    /// The edge of the 4.2 mm wall of #20595's loft: the trim on one face kinks at a knot by 3.4
    /// degrees (#7) and the one on the other turns too sharply somewhere else (#13), beside a curve
    /// that runs on smoothly. Both are bridged within the edge's tolerance, and the kink alone is
    /// too; the edge's curve and its tolerance stay as they were.
    ///
    /// While a kink counted as a test no bridge is for, it kept the other trim from its bridge as
    /// well, and the wall was built only by a second, certified run of the whole shell.
    #[test]
    fn a_trim_that_kinks_is_bridged_alone_and_beside_a_sharp_one() {
        for beside in [false, true] {
            let mut s = Stepped::cube();
            let clean = s.failed();
            let [t0, t1] = s.range();
            let place = |share: f64| t0 + share * (t1 - t0);
            let step = 0.4 * s.tolerance();
            let (a, b) = (s.along(0), s.along(1));
            s.shape_trim(kinked, 0, place(0.3), a * step);
            if beside {
                s.step_trim(1, place(0.7), b * step);
            }
            let new: Vec<u64> = s.failed().difference(&clean).copied().collect();
            let expected: &[u64] = if beside { &[7, 13] } else { &[7] };
            assert_eq!(new, expected);

            let text = |s: &Stepped| {
                let edge = s.b.edge(s.e).unwrap();
                format!("{:?} {} {:?}", edge.curve, edge.tolerance, s.counts())
            };
            let before = text(&s);
            let healed = heal(&mut s);
            assert_eq!(healed.len(), expected.len(), "{healed:?}");
            assert_eq!(s.failed(), clean, "beside a sharp one: {beside}");
            assert_eq!(text(&s), before);
            assert!(s.off(0).max(s.off(1)) <= s.tolerance());
        }
    }

    /// An edge whose own curve has the corner (#8), its trims with it (#7), was given that corner:
    /// it is not rounded away, however wide a gap is allowed.
    #[test]
    fn a_corner_of_the_edge_itself_is_kept() {
        let mut s = Stepped::cube();
        let clean = s.failed();
        let [t0, t1] = s.range();
        let place = 0.5 * (t0 + t1);
        let step = (s.along(0) + s.along(1)) * (0.4 * s.tolerance());
        s.shape_edge(kinked, place, step);
        s.shape_trim(kinked, 0, place, step);
        s.shape_trim(kinked, 1, place, step);
        let new: Vec<u64> = s.failed().difference(&clean).copied().collect();
        assert_eq!(new, [7, 8]);

        let text = |s: &Stepped| {
            let trims = [0, 1].map(|i| eu1::uv_trim_curve(&s.b, s.trims[i].0).unwrap().0.cloned());
            let edge = s.b.edge(s.e).unwrap();
            format!("{:?} {trims:?} {}", edge.curve, edge.tolerance)
        };
        let before = text(&s);
        let most = 64.0 * s.tolerance();
        let (healed, asked) = heal_within(&mut s, most, true);
        assert!(asked.is_empty(), "{asked:?}");
        assert!(healed.is_empty(), "{healed:?}");
        assert_eq!(text(&s), before);
    }

    /// Where the trims step apart by more than the edge's tolerance, no bridge lies within it: the
    /// body is left as it was, and so it is where the caller finds something else within the wider
    /// gap. Allowed it, the bridge is made, and the edge and its two vertices take the gap proved as
    /// their tolerance, the very one the caller was asked about. Of the bridges that could be made
    /// the nearest is taken, the widest here, whose trim is back a little nearer the edge where it
    /// ends: less than the step itself. Every other edge and vertex keeps its own.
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
        assert!(heal(&mut s).is_empty());
        assert_eq!(text(&s), before.0);

        let most = 64.0 * tolerance;
        let (made, refused) = heal_within(&mut s, most, false);
        assert!(made.is_empty(), "{made:?}");
        assert_eq!(refused.len(), 1, "asked once, for the bridge it would take");
        assert_eq!(text(&s), before.0);

        let (made, asked) = heal_within(&mut s, most, true);
        assert_eq!(asked, refused);
        assert_eq!(made.len(), 2);
        let proved = made.iter().fold(0.0_f64, |m, h| m.max(h.certified_gap));
        assert!((0.8 * wide..wide).contains(&proved), "{proved}");
        assert_eq!(s.b.edge(s.e).unwrap().tolerance, proved);
        assert_eq!(asked, [proved]);
        assert!(s.off(0).max(s.off(1)) <= proved);
        let wider = widths(&s)
            .into_iter()
            .zip(before.1)
            .filter(|(now, was)| now != was);
        let wider: Vec<f64> = wider.map(|(now, _)| now).collect();
        assert_eq!(wider, [proved; 3], "the edge and its two vertices");
        assert_eq!(s.failed(), clean);
    }

    /// (#35649 review) An edge's own curve is bridged only against the trims of all its faces. With one
    /// of them missing its gap on that face would not be proved, so the body is left as it is; made
    /// first, as the callers do, that trim steps like the edge, and all three are bridged. Without
    /// this the edge took the bridge proved on the one side alone.
    #[test]
    fn an_edge_that_lacks_a_trim_keeps_its_own_curve() {
        let mut s = Stepped::cube();
        let clean = s.failed();
        let [t0, t1] = s.range();
        let place = 0.5 * (t0 + t1);
        let step = (s.along(0) + s.along(1)) * (0.4 * s.tolerance());
        s.step_edge(place, step);
        s.step_trim(0, place, step);
        let none = eu1::UvTrimCurveArg::Null;
        eu1::set_uv_trim_curve(&mut s.b, s.trims[1].0, none, 0.0, true, None).unwrap();

        let curve = |s: &Stepped| format!("{:?}", s.b.edge(s.e).unwrap().curve);
        let before = curve(&s);
        assert!(heal(&mut s).is_empty());
        assert_eq!(curve(&s), before);

        crate::topology::brep::p2::create_missing_uv_trim_curves(&s.k, &mut s.b).unwrap();
        assert_eq!(heal(&mut s).len(), 2);
        assert_ne!(curve(&s), before);
        assert_eq!(s.failed(), clean);
    }

    /// (#34749 review) A trim that lies off its straight edge already, where it steps, is not
    /// bridged without leave: the bridge would lie as far off, and the edge would take that as its
    /// tolerance though the caller allowed no growth. With leave, an edge may take up to
    /// [`MOST_GROWTH`] of its own tolerances, though the caller's most is less: a trim five off is
    /// bridged once the caller finds that clear, and left where the caller does not. One 150 off
    /// is left either way, and the caller is not asked.
    #[test]
    fn a_trim_already_off_its_edge_is_not_bridged_without_leave() {
        for off in [5.0, 150.0] {
            let mut s = Stepped::cube();
            let clean = s.failed();
            let [t0, t1] = s.range();
            let step = s.along(0) * (off * s.tolerance());
            s.step_trim(0, 0.5 * (t0 + t1), step);
            assert!(s.failed().is_superset(&[13].into()));

            let text = |s: &Stepped| {
                let trim = eu1::uv_trim_curve(&s.b, s.trims[0].0).unwrap().0.cloned();
                format!("{trim:?} {}", s.tolerance())
            };
            let before = text(&s);
            let healed = heal(&mut s);
            assert!(healed.is_empty(), "{healed:?}");
            assert_eq!(text(&s), before);

            let (was, most) = (off * s.tolerance(), 2.0 * s.tolerance());
            let within = off < MOST_GROWTH;
            let (healed, refused) = heal_within(&mut s, most, false);
            assert!(healed.is_empty(), "{healed:?}");
            assert_eq!(refused.len(), usize::from(within), "{refused:?}");
            assert_eq!(text(&s), before);

            let (healed, asked) = heal_within(&mut s, most, true);
            assert_eq!(healed.len(), usize::from(within));
            assert_eq!(asked, refused);
            let [proved] = asked[..] else {
                assert_eq!(text(&s), before);
                continue;
            };
            assert!(most < proved && proved <= 1.01 * was, "{proved} {was}");
            assert_eq!(s.tolerance(), proved);
            assert_eq!(s.failed(), clean);
        }
    }

    /// (#34749 review) From an edge tolerance of zero or less, or one that is no number, there is no
    /// stretch to begin with, and none longer than it: the healing leaves the edge as it is at once.
    #[test]
    fn an_edge_without_a_positive_tolerance_is_left_alone() {
        for tolerance in [0.0, -1e-6, f64::NAN] {
            let mut s = Stepped::cube();
            let [t0, t1] = s.range();
            let step = s.along(0) * (0.4 * s.tolerance());
            s.step_trim(0, 0.5 * (t0 + t1), step);
            s.b.edge_mut(s.e).unwrap().tolerance = tolerance;
            let healed = heal(&mut s);
            assert!(healed.is_empty(), "{tolerance}: {healed:?}");
        }
    }

    /// (#34749 review) The tries end whatever the edge's tolerance is: none from zero, below zero or
    /// no number, where the old sequence went on for ever (cut here at 1000), and a bounded number
    /// from the smallest one a number can hold. An ordinary edge has all of its reaches.
    #[test]
    fn the_reaches_end_from_any_tolerance() {
        let tries = |tolerance: f64| reaches(tolerance, 100.0).take(1000).count();
        for tolerance in [0.0, -0.0, -1e-6, f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
            assert_eq!(tries(tolerance), 0, "{tolerance}");
        }
        assert_eq!(tries(5e-324), MOST_REACHES);
        // 64, 256, 1024, 4096 and 16384 times 5e-4 mm reach up to an eighth of 100 mm
        assert_eq!(tries(5e-4), 5);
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
