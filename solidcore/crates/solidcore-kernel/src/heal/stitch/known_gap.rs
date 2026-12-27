//! Not upstream: which of two edges on one curve a stitch keeps, where a face beside them is a
//! blend (or a sweep) that evaluates as its definition.
//!
//! A blend's rail is one curve twice: the edge of the blend's face and the edge the rail made
//! on the wall it runs along are copies of it, each with its trim curve on its own face at the
//! curve's own parameters. [`select_topology_to_keep`](super::p1::select_topology_to_keep)
//! drops samples of each copy onto the other's face to see which is closer. A rail lies on the
//! border of the blend's domain, where a local drop never proves its foot, so each of those
//! samples took a global search on the definition: 150 to 300 of them a face, to choose
//! between two copies of one curve.
//!
//! Here the point of the face that belongs to a sample is read off the trim curve instead. Its
//! distance is at least the distance to the face, so a pair is only taken where every sample is
//! proved within the limit the drops are held to; any other pair is left to the drops.
//!
//! Beside other faces the choice stays the drops' own, as it decides the order of the body's
//! faces and edges, which saved picks by number hold: only where one drop shows it already
//! ([`one_drop_choice`]) are the others left out.

use super::p1::KeepChoice;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::heal::gap::{certified_net_bound, certified_triangle_upper, surface_point_partials};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::p2::SurfaceEvaluate;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::{edge, Brep, EdgeId, FaceId};

const OP: &str = "heal::stitch::known_gap";

/// How often the step round the farthest sample is halved to follow the gap between samples.
const HALVINGS: usize = 8;

/// How many times farther than the kept copy the other one has to lie for one drop to show the
/// choice, and how far (per unit of its place) at least: well over what a drop's own rounding or a
/// peak between two samples can move the drops' two distances against each other.
const PLAIN: f64 = 1.5;
const PLAIN_GAP: f64 = 1e-10;

/// The choice between `edges`, whose faces are `faces`, where both lie on one curve at the same
/// parameters and one of the faces evaluates as its definition: one whose distance from the
/// other's faces is proved within `limit`, with that distance's bound. `None` where the pair is
/// no such pair or neither is proved: the caller measures.
///
/// # Errors
///
/// [`SolidError::NotFound`](crate::SolidError::NotFound) for a dangling id; the unported and
/// cancelled errors of the evaluations.
pub(super) fn one_curve_choice(
    k: &Kernel,
    b: &Brep,
    edges: [EdgeId; 2],
    faces: [&[FaceId]; 2],
    limit: f64,
) -> Result<Option<KeepChoice>> {
    let ([edge1, edge2], [faces1, faces2]) = (edges, faces);
    let defined = |faces: &[FaceId]| -> Result<bool> {
        for &face in faces {
            if fp2::surface(b, face)?.is_some_and(|s| evaluates_its_definition(k, s)) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut tries = [(edge1, edge2, faces2, true), (edge2, edge1, faces1, false)];
    // (a rail is measured against its wall before its blend: the wall is the cheap one, and
    // either distance decides, as the smaller of the two drops did)
    match (defined(faces1)?, defined(faces2)?) {
        (false, false) => return one_drop_choice(k, b, edges, faces, limit),
        (false, true) => tries.reverse(),
        (true, _) => {}
    }
    // (with the `attempts` feature, each pair left to the drops is logged with its reasons)
    let tried = crate::attempts::begin("heal.stitch.one_curve");
    let mut left = [""; 2];
    for ((keep, delete, faces, keep_first), why) in tries.into_iter().zip(&mut left) {
        match farthest_from_faces(k, b, keep, delete, faces, (limit, false))? {
            Ok(farthest) => {
                tried.built();
                return Ok(Some(KeepChoice {
                    max_distance: farthest.gap,
                    keep_first,
                }));
            }
            Err(reason) => *why = reason,
        }
    }
    tried.failed(&left);
    Ok(None)
}

/// The choice [`select_topology_to_keep`](super::p1::select_topology_to_keep) makes from all its
/// drops, where one of them shows it: the copy it keeps lies within a distance of the other's
/// faces at every sample, and the other one's drop at one of the same samples is plainly longer.
/// `None` where that does not show it.
///
/// # Errors
///
/// Those of [`one_curve_choice`] and of the drop.
fn one_drop_choice(
    k: &Kernel,
    b: &Brep,
    edges: [EdgeId; 2],
    faces: [&[FaceId]; 2],
    limit: f64,
) -> Result<Option<KeepChoice>> {
    let ([edge1, edge2], [faces1, faces2]) = (edges, faces);
    let tried = crate::attempts::begin("heal.stitch.one_drop");
    let reach = |keep, delete, faces: &[FaceId]| -> Result<Option<Farthest>> {
        // (a straight edge on a plane is measured at its ends alone)
        if edge::curve(b, keep)?.is_none_or(|c| matches!(c.degree(), Ok(0 | 1) | Err(_))) {
            return Ok(None);
        }
        Ok(farthest_from_faces(k, b, keep, delete, faces, (limit, true))?.ok())
    };
    let (Some(first), Some(second)) = (reach(edge1, edge2, faces2)?, reach(edge2, edge1, faces1)?)
    else {
        tried.none("no bound");
        return Ok(None);
    };
    let keep_first = first.gap < second.gap;
    let (near, far, edge, faces) = if keep_first {
        (first, second, edge2, faces1)
    } else {
        (second, first, edge1, faces2)
    };
    let (Some(curve), Some(&face)) = (edge::curve(b, edge)?, faces.get(far.face)) else {
        return Ok(None);
    };
    let Some(surface) = fp2::surface(b, face)? else {
        return Ok(None);
    };
    let size = 1.0 + curve.evaluate_point(k, far.at)?.max_dimension();
    let plain = |gap: f64| gap > PLAIN * near.gap + PLAIN_GAP * size && gap < BIG_DOUBLE;
    // (the bound of the other is over its drop: where it is not plain, the drop is not)
    if !plain(far.gap) {
        tried.none("no plain choice");
        return Ok(None);
    }
    let there = Extent1d::from_value(far.at);
    let domain = fp2::uv_domain(b, face)?;
    let drop = curve.surface_max_distance_between(k, &there, surface, &domain, 2, None)?;
    if !plain(drop.max_distance) {
        tried.none("no plain drop");
        return Ok(None);
    }
    tried.built();
    Ok(Some(KeepChoice {
        max_distance: near.gap,
        keep_first,
    }))
}

/// How far a curve is proved to lie at most from the faces beside it, and its sample where that
/// was the most.
#[derive(Debug, Clone, Copy)]
struct Farthest {
    gap: f64,
    /// The curve's parameter at that sample, one the drops take too.
    at: f64,
    /// Which of the faces.
    face: usize,
}

/// A proved distance, or why there is none.
type Proved = core::result::Result<Farthest, &'static str>;

/// Whether an evaluation of `surface` on `k` now is its definition's, not its net's.
fn evaluates_its_definition(k: &Kernel, surface: &Surface) -> bool {
    if let SurfaceKind::ProceduralBlend(blend) = surface.kind() {
        return !blend.net_answers(k);
    }
    surface
        .procedural_sweep()
        .is_some_and(|s| !s.sweep.net_answers(k))
}

/// The bound of [`farthest_from`] of `keep` over the `faces` of `delete` (`held`: its limit, and
/// whether each sample is moved to its foot).
fn farthest_from_faces(
    k: &Kernel,
    b: &Brep,
    keep: EdgeId,
    delete: EdgeId,
    faces: &[FaceId],
    held: (f64, bool),
) -> Result<Proved> {
    let (Some(kept), Some(deleted)) = (edge::curve(b, keep)?, edge::curve(b, delete)?) else {
        return Ok(Err("no curve"));
    };
    let kept = (kept, edge::interval(b, keep)?);
    let deleted = (deleted, edge::interval(b, delete)?);
    // copies of one curve: apart by no more than the stitch calls coincident
    let same = held.0.min(edge::tolerance(b, keep)?) / 1000.0;
    let mut farthest = Farthest {
        gap: 0.0,
        at: kept.1.min(),
        face: 0,
    };
    for (i, &face) in faces.iter().enumerate() {
        let (Some(surface), Some(trim)) = (fp2::surface(b, face)?, trim_on(b, delete, face)?)
        else {
            return Ok(Err("no trim curve"));
        };
        let on = (surface, fp2::uv_domain(b, face)?, trim);
        match farthest_from(k, kept, deleted, on, same, held)? {
            Ok(here) if here.gap > farthest.gap => farthest = Farthest { face: i, ..here },
            Ok(_) => {}
            Err(reason) => return Ok(Err(reason)),
        }
    }
    Ok(Ok(farthest))
}

/// The trim curve of `e` on `face`.
fn trim_on(b: &Brep, e: EdgeId, face: FaceId) -> Result<Option<&Curve>> {
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)? == Some(face) {
            if let (Some(trim), _) = eu1::uv_trim_curve(b, eu)? {
                return Ok(Some(trim));
            }
        }
    }
    Ok(None)
}

/// A bound on how far `kept` is from the face `on` (its surface, domain and the trim curve of
/// `deleted`), sampled as densely as the drops
/// ([`Curve::surface_max_distance_between`]) and followed between the samples round the
/// farthest. The reason instead where the curves are more than `same` apart at a parameter, or a
/// sample is not proved within `limit`. With `to_foot`, the trim curve's point is first moved
/// towards the sample's foot, which takes out how far the trim runs beside it.
fn farthest_from(
    k: &Kernel,
    kept: (&Curve, Extent1d),
    deleted: (&Curve, Extent1d),
    on: (&Surface, Extent2d, &Curve),
    same: f64,
    (limit, to_foot): (f64, bool),
) -> Result<Proved> {
    k.check_cancelled(OP)?;
    let ((curve, range), (other, other_range), (surface, domain, trim)) = (kept, deleted, on);
    if !same_range(&range, &other_range) {
        return Ok(Err("another interval"));
    }
    let bound = certified_net_bound(k, surface).filter(|&bound| bound <= limit);
    let knots = |v| -> Result<usize> { Ok(SurfaceEvaluate::knots(surface, k, v, None)?.0.len()) };
    let steps =
        21 + curve.number_natural_knots(k)? + knots(SurfParamType::U)? + knots(SurfParamType::V)?;

    let gap_at = |per: f64| -> Result<core::result::Result<f64, &'static str>> {
        let t = range.evaluate(per);
        let at = t.max(other_range.min()).min(other_range.max());
        let (Some(p), Some(q), Some(uv)) = (
            ignored(curve.evaluate_point(k, t))?,
            ignored(other.evaluate_point(k, at))?,
            ignored(trim.evaluate_point(k, at))?,
        ) else {
            return Ok(Err("not evaluated"));
        };
        // (the ends are the vertices', which are joined already)
        let inside = per > 0.0 && per < 1.0;
        if inside && p.distance(q) > same {
            return Ok(Err("another curve"));
        }
        let uv = domain.clamp_point(Point2::new(uv.x, uv.y));
        if to_foot {
            let mut gap = BIG_DOUBLE;
            for uv in [uv, domain.clamp_point(towards_foot(k, surface, uv, p)?)] {
                if let Some(q) = ignored(surface.evaluate_point(k, uv))? {
                    gap = gap.min(p.distance(q));
                }
            }
            return Ok(if gap <= limit {
                Ok(gap)
            } else {
                Err("past the limit")
            });
        }
        Ok(distance_at(k, surface, uv, p, bound, limit)?.ok_or("past the limit"))
    };

    let (mut farthest, mut per) = (0.0_f64, 0.0);
    for i in 0..=steps {
        let sample = i as f64 / steps as f64;
        let gap = match gap_at(sample)? {
            Ok(gap) => gap,
            Err(reason) => return Ok(Err(reason)),
        };
        if gap > farthest {
            (farthest, per) = (gap, sample);
        }
    }
    let at = range.evaluate(per);
    let mut step = 1.0 / steps as f64;
    for _ in 0..HALVINGS {
        step *= 0.5;
        for sample in [per - step, per + step] {
            if !(0.0..=1.0).contains(&sample) {
                continue;
            }
            let gap = match gap_at(sample)? {
                Ok(gap) => gap,
                Err(reason) => return Ok(Err(reason)),
            };
            if gap > farthest {
                (farthest, per) = (gap, sample);
            }
        }
    }
    Ok(Ok(Farthest {
        gap: farthest,
        at,
        face: 0,
    }))
}

/// `uv` moved one step (Gauss-Newton) towards the foot of `p` on `surface`; `uv` itself where the
/// surface has no two directions there.
fn towards_foot(k: &Kernel, surface: &Surface, uv: Point2, p: Point3) -> Result<Point2> {
    let [s, su, sv] = surface_point_partials(k, surface, uv)?;
    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (a, c) = ((p - s).dot(su), (p - s).dot(sv));
    let det = e * g - f * f;
    let foot = Point2::new(uv.x + (a * g - c * f) / det, uv.y + (c * e - a * f) / det);
    // (also false for a partial that is no number)
    let turned = det > 1e-9 * e * g;
    Ok(if turned && foot.x.is_finite() && foot.y.is_finite() {
        foot
    } else {
        uv
    })
}

/// Whether two edges of one curve run over the same part of it, up to what a split of each at
/// one point can differ by. Only a first filter: every sample is measured, the ends too.
fn same_range(a: &Extent1d, b: &Extent1d) -> bool {
    let slack = 1e-3 * (a.max() - a.min()).abs();
    (a.min() - b.min()).abs() <= slack && (a.max() - b.max()).abs() <= slack
}

/// The largest distance between two edges' curves at one parameter, sampled as densely as
/// [`Curve::curve_max_distance_between`], where it is nowhere over `same`: the edges are then
/// copies of one curve and need no sample solved for. `None` for any other pair.
///
/// # Errors
///
/// The unported and cancelled errors of the evaluations; those of the knot queries.
pub(super) fn one_curve_distance(
    k: &Kernel,
    first: (&Curve, &Extent1d),
    second: (&Curve, &Extent1d),
    same: f64,
) -> Result<Option<f64>> {
    let ((curve, range), (other, other_range)) = (first, second);
    if !same_range(range, other_range) {
        return Ok(None);
    }
    let steps = 21 + curve.knots(k, None)?.0.len() + other.knots(k, None)?.0.len();
    let mut farthest = 0.0_f64;
    for i in 0..=steps {
        let t = range.evaluate(i as f64 / steps as f64);
        let at = t.max(other_range.min()).min(other_range.max());
        let (Some(p), Some(q)) = (
            ignored(curve.evaluate_point(k, t))?,
            ignored(other.evaluate_point(k, at))?,
        ) else {
            return Ok(None);
        };
        let distance = p.distance(q);
        if distance <= same {
            farthest = farthest.max(distance);
        } else {
            return Ok(None);
        }
    }
    Ok(Some(farthest))
}

/// Whether `curve` over `range` can only be split by `p` at an end `p` already lies on, so that
/// a search for `p` along it finds nothing to split (`ends`: the points of its vertices).
///
/// Read off the control points of a non-rational spline, whose spans lie in the hulls of
/// `degree + 1` of them. A run of legs from an end within 60 degrees of the first makes the
/// curve leave that end at half its speed or more, so within a quarter of `tol` of `p` it is
/// less than `tol` from the end's vertex, which the split refuses as too close
/// ([`super::p1::check_interior_edge`]). Every other span's box has to be farther than `tol`.
/// `false` where that does not show it: the caller searches.
///
/// # Errors
///
/// The unported and cancelled errors of reading the spline.
pub(super) fn near_only_at_its_ends(
    curve: &Curve,
    range: &Extent1d,
    ends: [Point3; 2],
    p: Point3,
    tol: f64,
) -> Result<bool> {
    let CurveKind::BSpline(spline) = curve.kind() else {
        return Ok(false);
    };
    if curve.natural_interval() != *range {
        return Ok(false);
    }
    let Some(net) = ignored(spline.canonical())? else {
        return Ok(false);
    };
    let (points, degree) = (&net.control_points, net.degree);
    if !net.weights.is_empty() || points.len() <= degree {
        return Ok(false);
    }
    let [start, end] = ends;
    let head = leaving(points.iter().copied(), start, p, tol);
    let tail = points.len() - leaving(points.iter().rev().copied(), end, p, tol);
    if head == 0 && tail == points.len() {
        return Ok(false);
    }
    let far = |span: &[Point3]| {
        let gap = |of: fn(&Point3) -> f64| {
            let (lo, hi) = span
                .iter()
                .map(of)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
            (lo - of(&p)).max(of(&p) - hi).max(0.0)
        };
        let [x, y, z] = [gap(|q| q.x), gap(|q| q.y), gap(|q| q.z)];
        (x * x + y * y + z * z).sqrt() > tol
    };
    Ok(points
        .windows(degree + 1)
        .enumerate()
        .all(|(j, span)| j + degree < head || j >= tail || far(span)))
}

/// How many of `points`, from an end on, keep leaving that end: 0 unless the end and its
/// `vertex` are both within a quarter of `tol` of `p` and the first leg is long beside `tol`.
fn leaving(mut points: impl Iterator<Item = Point3>, vertex: Point3, p: Point3, tol: f64) -> usize {
    let Some(mut last) = points.next() else {
        return 0;
    };
    let near = 0.25 * tol;
    if !(last.distance(p) <= near && last.distance(vertex) <= near) {
        return 0;
    }
    let mut first: Option<Vec3> = None;
    let mut count = 1;
    for q in points {
        let leg = q - last;
        let length = leg.length();
        match first {
            None if length > 20.0 * tol => first = Some(leg / length),
            None => return 0,
            Some(d) if leg.dot(d) >= 0.5 * length => {}
            Some(_) => break,
        }
        last = q;
        count += 1;
    }
    count
}

/// A bound within `limit` on the distance of `p` from `surface`'s point at `uv`: the net's
/// point and its certified `bound` where they suffice, else the surface's own point.
fn distance_at(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    p: Point3,
    bound: Option<f64>,
    limit: f64,
) -> Result<Option<f64>> {
    if let Some(bound) = bound {
        let on_net = ignored(NetScope::with_net(k, || surface.evaluate_point(k, uv)))?;
        let upper = on_net.and_then(|q| certified_triangle_upper(p, q, bound));
        if let Some(upper) = upper.filter(|&upper| upper <= limit) {
            return Ok(Some(upper));
        }
    }
    let point = ignored(surface.evaluate_point(k, uv))?;
    Ok(point.map(|q| p.distance(q)).filter(|&d| d <= limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
    use crate::surface::procedural_blend::BlendCounts;

    /// A curve 1e-4 past the border of a round: bounded from its trim curve without one solve
    /// on the round's definition, never below what the drops measure, and left to them where
    /// the limit is smaller than the gap or the curves are not one curve.
    #[test]
    fn a_rail_is_bounded_from_its_trim_curve_without_a_drop() {
        let (k, round) = crate::surface::extend::test_support::round_blend(1, true);
        let round = Surface::from(round);
        let domain = SurfaceEvaluate::natural_uv_domain_with_nurb(&round, &k).unwrap();
        let (lo, hi) = (domain.min(), domain.max());
        let at = |u: f64, v: f64| round.evaluate_point(&k, Point2::new(u, v)).unwrap();
        let line = |dim, a, z| Curve::from(BSplineCurve::create_line_segment(dim, a, z).unwrap());
        // along the border v = lo.y, moved off it the way the round leaves it
        let edge = at(lo.x, lo.y);
        let out = (edge - at(lo.x, lo.y + 1e-3 * (hi.y - lo.y))).unitize_or_z() * 1e-4;
        let rail = line(3, edge + out, at(hi.x, lo.y) + out);
        let trim = line(
            2,
            Point3::new(lo.x, lo.y, 0.0),
            Point3::new(hi.x, lo.y, 0.0),
        );
        let range = rail.natural_interval();
        assert_eq!(range, trim.natural_interval());

        let measured = rail
            .surface_max_distance_between(&k, &range, &round, &domain, 0, None)
            .unwrap()
            .max_distance;
        assert!((measured - 1e-4).abs() < 1e-8, "{measured}");

        let bounded = |other: &Curve, limit| {
            let on = (&round, domain, &trim);
            farthest_from(&k, (&rail, range), (other, range), on, 1e-8, (limit, false))
                .unwrap()
                .ok()
                .map(|farthest| farthest.gap)
        };
        k.blend_counts.set(BlendCounts::default());
        let known = bounded(&rail, 1e-2).unwrap();
        let counts = k.blend_counts.get();
        assert_eq!(counts.solves, 0, "{counts:?}");
        assert!(counts.net_evaluations > 0, "{counts:?}");
        assert!(known >= measured - 1e-12 && known <= 1e-2, "{known}");

        assert!(bounded(&rail, 5e-5).is_none());
        let apart = line(3, edge, at(hi.x, lo.y));
        assert!(bounded(&apart, 1e-2).is_none());
    }

    /// Two copies of one curve, on a wall that holds it and on a patch that runs a hair beside
    /// it: one drop shows the choice all the drops make, whichever edge is asked first. Two
    /// faces that both hold the curve show none.
    #[test]
    fn one_drop_shows_the_copy_the_drops_keep() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::topology::brep::p2::{create_missing_uv_trim_curves, ArenaNotifyState};
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;

        // over x 0..10, a parabola of height `top` along y = 0, straight away from it to `far`
        let patch = |far: f64, top: f64| {
            let net: Vec<Point3> = (0..9)
                .map(|n| {
                    let (i, j) = (f64::from(n % 3), f64::from(n / 3));
                    let z = if n % 3 == 1 { top } else { 0.0 };
                    Point3::new(5.0 * i, 0.5 * far * j, z)
                })
                .collect();
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 2,
                control_points: &net,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[3, 3],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap()
        };
        for off in [2e-5, 0.0] {
            let mut k = Kernel::default();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            let faces = [patch(8.0, 2.0), patch(-8.0, 2.0 + off)].map(|surface| {
                let domain = surface.natural_uv_domain();
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let this_face = |f| arena_identity(CacheObject::Face(f));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &this_face,
                };
                let surface = Some(Surface::from(surface));
                create_face_from_surface(&mut k, &mut b, surface, &domain, &mut fenv).unwrap()
            });
            create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let [wall, beside] = faces.map(|f| {
                let edges = crate::topology::face::p4::edges(&b, f, None, false, None).unwrap();
                let along = |e: &EdgeId| {
                    let curve = edge::curve(&b, *e).unwrap().unwrap();
                    let middle = curve.natural_interval().mid();
                    curve.evaluate_point(&k, middle).unwrap().y.abs() < 1e-9
                };
                edges.into_iter().find(along).unwrap()
            });
            // the patch's edge is the wall's curve
            let copy = edge::curve(&b, wall).unwrap().cloned();
            b.edge_mut(beside).unwrap().curve = copy;

            let limit = 1e-3;
            let drops = |edge: EdgeId, face: FaceId| {
                let curve = edge::curve(&b, edge).unwrap().unwrap();
                let (range, surface) = (
                    edge::interval(&b, edge).unwrap(),
                    fp2::surface(&b, face).unwrap().unwrap(),
                );
                let domain = fp2::uv_domain(&b, face).unwrap();
                curve
                    .surface_max_distance_between(&k, &range, surface, &domain, 0, None)
                    .unwrap()
                    .max_distance
            };
            let ends = [(wall, faces[0]), (beside, faces[1])];
            for [(e1, f1), (e2, f2)] in [ends, [ends[1], ends[0]]] {
                let shown = one_curve_choice(&k, &b, [e1, e2], [&[f1], &[f2]], limit).unwrap();
                if off == 0.0 {
                    assert!(shown.is_none());
                    continue;
                }
                let keeps_first = drops(e2, f1) >= drops(e1, f2);
                assert_eq!(shown.unwrap().keep_first, keeps_first);
                assert_eq!(keeps_first, e1 == beside);
            }
        }
    }

    /// A vertex at a rail's own end needs no search along it, also where the rail closes on
    /// itself; one it passes elsewhere does.
    #[test]
    fn a_vertex_at_a_curve_s_end_is_not_searched_for() {
        let tol = 1e-5;
        let point = |x, y| Point3::new(x, y, 0.0);
        let curve = |degree: usize, points: &[Point3]| {
            let spans = points.len() - degree;
            let knots: Vec<f64> = (0..=spans).map(|i| i as f64).collect();
            let mut mult = vec![1; spans + 1];
            (mult[0], mult[spans]) = (degree + 1, degree + 1);
            let spline = BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &mult,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            });
            Curve::from(spline.unwrap())
        };
        let ends = |c: &Curve, p: Point3| {
            let k = Kernel::default();
            let range = c.natural_interval();
            let at = |t| c.evaluate_point(&k, t).unwrap();
            let ends = [at(range.min()), at(range.max())];
            near_only_at_its_ends(c, &range, ends, p, tol).unwrap()
        };
        let hull = [
            point(0.0, 0.0),
            point(4.0, 1.0),
            point(8.0, 0.0),
            point(12.0, 3.0),
        ];
        let open = curve(3, &hull);
        assert!(ends(&open, point(0.0, 0.0)));
        assert!(ends(&open, point(12.0, 3.0)));
        // off its ends
        assert!(!ends(&open, point(0.0, 1.0)));
        // back through its own start on the way
        let [o, a, b, z] =
            [(0.0, 0.0), (5.0, 5.0), (5.0, -5.0), (-9.0, 1.0)].map(|(x, y)| point(x, y));
        assert!(!ends(&curve(1, &[o, a, b, o, z]), o));
        // a closed one, a vertex at both its ends
        assert!(ends(&curve(1, &[o, a, b, o]), o));
        // one curve is as far from itself as nothing, another is not measured
        let k = Kernel::default();
        let range = open.natural_interval();
        let copy = open.clone();
        let apart = |c: &Curve| one_curve_distance(&k, (&open, &range), (c, &range), 1e-8).unwrap();
        assert_eq!(apart(&copy), Some(0.0));
        let mut moved = hull;
        moved[1].y += 1.0;
        assert_eq!(apart(&curve(3, &moved)), None);
    }
}
