//! Where an open end is cut whose end face meets another in a valley under the blend.
//!
//! Not upstream. An open end's sheet is cut by its end face continued
//! ([`crate::blend::fillet_cliff_overflow::cut_fillet_at_open_end`]), and the trim at the
//! creases takes off what of it stands out of the body. Past a ridge the end face continued
//! lies over the body, so that is all; past a valley (a concave edge) it lies in the body,
//! under the face beyond, and the sheet ended there would leave the material between the two.
//! Such an end is cut above both faces instead, square to the blended edge: the trim then ends
//! the blend on each face along its own crease. The trace is asked to run that far past the
//! edge's end before it starts ([`reach_past_valleys`]). Where it still ends under those faces, the
//! end face cuts it, and the material between the two stays.
//!
//! An end stays at its end face, and what lies past the valley stays too, where a face past it
//! belongs to another blend ([`meets_another_blend`]): the edges on both sides of a low step picked
//! together each end at the step.
//!
//! What the trim takes off past an end is the blend's own only if its band comes to that end
//! ([`comes_to_cut`]), and out of the band's reach only within its section ([`OwnEnd`]).

use std::collections::{BTreeMap, BTreeSet};

use super::trim_at_creases::{curve_plane_crossing, edge_unit_dir_leaving};
use crate::blend::contact_crossings::void_faceuse;
use crate::blend::edge_support::outward_normal_near;
use crate::blend::fillet_overflow::{edge_curve, edge_on_surface, outward_plane, plane_of};
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::curve::iso_curve::IsoCurve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::ANG_TOL_RAD;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::plane::Plane;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, ShellId, VertexId};

/// How many side edges past the blended edge's end are followed on each of its faces for a
/// valley ([`valley_at_a_side`]); the end's faces are looked at whole past that.
const SIDES: usize = 32;

/// The spans a curved edge between two end faces is followed in.
const EDGE_SPANS: u32 = 16;

/// How often the faces over a blend's section are looked for again where the rails stand further
/// apart at the height of those found.
const PASSES: usize = 4;

/// The least height of a cut over the faces under it that is looked for, in tolerances: more than
/// the ten within which the sheet's end counts as on the cut.
const CLEARANCE: f64 = 50.0;

/// The spans a blend's section is read in across its width ([`strands`]).
const STRANDS: u32 = 8;

/// The faces an open end's blend ends on, and where its sheet is cut.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct EndFaces {
    /// The faces, the end face first.
    pub faces: Vec<FaceId>,
    /// The cut above them; `None` where the end face continued cuts: where it lies over them all,
    /// where a hollow of the body lies under them ([`holds_a_hollow`]), and where one of the
    /// blend's rails ends before every cut over them. That one ends on the end face alone.
    pub cut: Option<ValleyCut>,
}

/// Where the sheet of an end past a valley is cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ValleyCut {
    /// A point of the cut's plane, on the blended edge's line past its end.
    pub at: Point3,
    /// The plane's unit normal: the way the blended edge leaves the body.
    pub away: Vec3,
}

/// The end's section plane: through the blended edge's end `origin`, square to the edge, whose
/// way out of the body is `away`. Heights are along `away` from it.
#[derive(Debug, Clone, Copy)]
struct Section {
    origin: Point3,
    away: Vec3,
}

/// A plane as the height of its points over the section plane.
#[derive(Debug, Clone, Copy)]
struct Slope {
    at: Point3,
    normal: Vec3,
    lean: f64,
}

impl Slope {
    fn height(&self, q: Point3) -> f64 {
        (self.at - q).dot(self.normal) / self.lean
    }
}

impl Section {
    /// Whether a face of the outward normal `normal` ends what runs along the blended edge: the
    /// edge's direction leaves the body through it. One it runs along, within the kernel's angle
    /// tolerance, or enters the body through is a wall that stands on the end, up which no
    /// height is found: the end face cuts the blend under it, and the wall stands.
    fn ends_on(&self, normal: Vec3) -> bool {
        normal.dot(self.away) > ANG_TOL_RAD
    }

    fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.away)
    }

    fn flat(&self, p: Point3) -> Point3 {
        p - self.away * self.height(p)
    }

    /// Planar `f` as heights; `None` for a face not planar.
    fn slope(&self, k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Slope>> {
        let Some(surface) = face::p2::surface(b, f)? else {
            return Ok(None);
        };
        if plane_of(k, surface)?.is_none() {
            return Ok(None);
        }
        let (at, normal) = outward_plane(k, b, f)?;
        Ok(Some(Slope {
            at,
            normal,
            lean: normal.dot(self.away),
        }))
    }

    /// The way the height of `to` gains on that of `from`, in the section plane.
    fn gain(&self, from: &Slope, to: &Slope) -> Vec3 {
        let gradient = |s: &Slope| (s.normal - self.away * s.lean) * (-1.0 / s.lean);
        gradient(to) - gradient(from)
    }

    /// The height of the top of `f`'s box: no point of `f` is higher.
    fn top_of(&self, k: &Kernel, b: &Brep, f: FaceId) -> Result<f64> {
        let mut bounds = crate::query::face::p1::calculate_bounding_box(k, b, f, false)?;
        // a face straight one way is boxed by its edges alone
        if !held_by_its_edges(k, b, f)? {
            if let Some(whole) = crate::query::face::p1::linear_face_surface_box(k, b, f)? {
                bounds = bounds.union(&whole);
            }
        }
        let (lo, hi) = (bounds.min, bounds.max);
        let pick = |a: f64, lo: f64, hi: f64| if a > 0.0 { hi } else { lo };
        Ok(self.height(Point3::new(
            pick(self.away.x, lo.x, hi.x),
            pick(self.away.y, lo.y, hi.y),
            pick(self.away.z, lo.z, hi.z),
        )))
    }
}

/// Whether `f` is straight one way all across it, so that its edges reach as high as it does. One
/// linear that way with a knot inside can bend there and rise between them.
fn held_by_its_edges(k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    let Some(surface) = face::p2::surface(b, f)? else {
        return Ok(false);
    };
    for way in [SurfParamType::U, SurfParamType::V] {
        if surface.degree_with_nurb(k, way)? == 1
            && surface
                .knots_with_nurb(k, way, None)
                .is_ok_and(|(knots, _)| knots.len() <= 2)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A face of a blend's sheet as it was traced, to the parameters it is trimmed to.
pub(super) type BandFace = (Surface, Extent2d);

/// An open end as the check of what the trim takes off there reads it.
#[derive(Debug)]
pub(super) struct OwnEnd<'a> {
    /// The faces the blend ends on here.
    pub faces: BTreeSet<FaceId>,
    /// The blended edge's end.
    pub at: Point3,
    /// The edge's unit direction into the body there.
    pub way: Vec3,
    /// The blended edge's curve.
    pub edge: &'a Curve,
    /// [`comes_to_cut`] of the end's cut; `None` where that is not known.
    pub comes: Option<bool>,
    /// The blend's faces.
    pub band: Vec<BandFace>,
}

impl OwnEnd<'_> {
    /// Whether `p`, a point of a face this end takes whole, may be the blend's own. `reach` is the
    /// box of its boundary.
    ///
    /// A blend that never comes to this end takes no face there whole. One that does may take what
    /// lies in its box: past a ridge the end's faces lie deeper in the body, where a curved edge
    /// has moved sideways and a varying round is wider, so the section at the end does not hold
    /// them. A point out of the box is its own if the way back along the edge meets the box and
    /// the point lies within the blend's section at its height ([`OwnEnd::in_section`]).
    ///
    /// # Errors
    /// A cancel.
    pub fn may_take(&self, k: &Kernel, reach: &Extent3d, p: Point3, tol: f64) -> Result<bool> {
        if self.comes == Some(false) {
            return Ok(false);
        }
        if reach.contains_point(p, tol) {
            return Ok(true);
        }
        // `meets_ray` widens the box by ten times the tolerance it is given
        if !reach.meets_ray(p, self.way, 0.1 * tol) {
            return Ok(false);
        }
        match self.in_section(k, p, tol) {
            Err(e) if e.is_cancelled() => Err(e),
            // a section that cannot be read refuses nothing
            within => Ok(within.unwrap_or(true)),
        }
    }

    /// Whether `p` lies on the edge's side of the blend's section by the plane through `p` square
    /// to the edge's end: no further from the edge than the section reaches, square to the line
    /// between its two ends. The faces the blend rolls on bound the section on its other sides, and
    /// they may bulge (a cylinder's side), so nothing is asked there. True where the band has no
    /// section at that height (a crest over all of it).
    fn in_section(&self, k: &Kernel, p: Point3, tol: f64) -> Result<bool> {
        let plane = Surface::from(Plane::from_normal(p, self.way));
        let domain = plane.natural_uv_domain_with_nurb(k)?;
        let crossing = |c: &Curve, near: Point3| {
            curve_plane_crossing(k, c, &plane, &domain, p, self.way, near, tol)
        };
        let straight = self.at + self.way * (p - self.at).dot(self.way);
        let edge = crossing(self.edge, straight)?.unwrap_or(straight);
        let mut section = Vec::new();
        for (surface, uv) in &self.band {
            for strand in strands(k, surface, uv, self.way)? {
                section.extend(crossing(&strand, edge)?);
            }
        }
        let mut chord = Vec3::new(0.0, 0.0, 0.0);
        let mut foot = edge;
        for (i, &a) in section.iter().enumerate() {
            for &b in section.iter().skip(i + 1) {
                if (b - a).length() > chord.length() {
                    chord = b - a;
                    foot = a;
                }
            }
        }
        if chord.length() <= tol {
            return Ok(true);
        }
        let mut out = self.way.cross(chord).unitize()?;
        let off = (foot - edge).dot(out);
        if off.abs() <= tol {
            return Ok(true); // the edge lies on the line between the ends: it has no far side
        }
        if off < 0.0 {
            out *= -1.0;
        }
        let furthest = section
            .iter()
            .fold(off.abs(), |most, &q| most.max((q - edge).dot(out)));
        Ok((p - edge).dot(out) <= furthest + tol)
    }
}

/// Curves of `surface` that run along the blend, spread over its width: its curves of one constant
/// parameter in `uv`, of the parameter whose curves run further along `way`.
fn strands(k: &Kernel, surface: &Surface, uv: &Extent2d, way: Vec3) -> Result<Vec<Curve>> {
    let (lo, hi) = (uv.min(), uv.max());
    let mid = Point2::new(f64::midpoint(lo.x, hi.x), f64::midpoint(lo.y, hi.y));
    let run = |a: Point2, b: Point2| -> Result<f64> {
        let (a, b) = (surface.evaluate_point(k, a)?, surface.evaluate_point(k, b)?);
        Ok((b - a).dot(way).abs())
    };
    let along_u = run(Point2::new(lo.x, mid.y), Point2::new(hi.x, mid.y))?;
    let along_v = run(Point2::new(mid.x, lo.y), Point2::new(mid.x, hi.y))?;
    let (fixed, from, to) = if along_u > along_v {
        (SurfParamType::V, lo.y, hi.y)
    } else {
        (SurfParamType::U, lo.x, hi.x)
    };
    (0..=STRANDS)
        .map(|i| {
            let at = from + (to - from) * (f64::from(i) / f64::from(STRANDS));
            let copy = surface.clone_for_evaluation()?;
            IsoCurve::from_surface(k, copy, fixed, at, true, false).map(Curve::from)
        })
        .collect()
}

/// Whether one of the free edges of `sheet_faces` lies on `cut`, the surface an open end's sheet
/// was cut by, within `tol`.
///
/// # Errors
/// Those of the topology walks and the evaluations.
pub(super) fn comes_to_cut(
    k: &Kernel,
    sheet: &Brep,
    sheet_faces: &[FaceId],
    cut: &Surface,
    tol: f64,
) -> Result<bool> {
    let plane = plane_of(k, cut)?;
    let domain = cut.natural_uv_domain_with_nurb(k)?;
    let options = DropPointOptions::default();
    for &f in sheet_faces {
        for e in face::p4::edges(sheet, f, None, false, None)? {
            if !edge::is_lamina(sheet, e)? {
                continue;
            }
            let curve = edge_curve(k, sheet, e)?;
            let ivl = edge::interval(sheet, e)?;
            let mut on_cut = true;
            for i in 0..=EDGE_SPANS {
                let t = ivl.evaluate(f64::from(i) / f64::from(EDGE_SPANS));
                let p = curve.evaluate_point(k, t)?;
                let off = if let Some((origin, normal)) = plane {
                    (p - origin).dot(normal).abs()
                } else {
                    let on = cut.drop_point::<NoObject>(k, p, &domain, &options)?;
                    if on.success {
                        cut.evaluate_point(k, on.result_uv)?.distance(p)
                    } else {
                        f64::INFINITY
                    }
                };
                if off > tol {
                    on_cut = false;
                    break;
                }
            }
            if on_cut {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The part of the convex polygon `part` on the side `out` (unit) of the line through `at`;
/// empty where it reaches no further than `tol` past that line.
fn part_past(part: &[Point3], at: Point3, out: Vec3, tol: f64) -> Vec<Point3> {
    let past = |p: Point3| (p - at).dot(out);
    let mut kept = Vec::new();
    if !part.iter().any(|&p| past(p) > tol) {
        return kept;
    }
    let ends = part.iter().zip(part.iter().cycle().skip(1));
    for (&p, &q) in ends {
        let (a, b) = (past(p), past(q));
        if a >= 0.0 {
            kept.push(p);
        }
        if (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0) {
            kept.push(p + (q - p) * (a / (a - b)));
        }
    }
    kept
}

/// Whether more than `tol` of the segment from `a` to `b` runs inside the convex polygon `part`.
fn crosses(part: &[Point3], a: Point3, b: Point3, tol: f64) -> bool {
    let Some(&first) = part.first() else {
        return false;
    };
    let ends = || part.iter().zip(part.iter().cycle().skip(1));
    let area = ends().fold(Vec3::new(0.0, 0.0, 0.0), |sum, (&p, &q)| {
        sum + (p - first).cross(q - first)
    });
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (&p, &q) in ends() {
        let inward = area.cross(q - p);
        let (da, db) = ((a - p).dot(inward), (b - p).dot(inward));
        if da <= 0.0 && db <= 0.0 {
            return false;
        }
        if da < 0.0 {
            lo = lo.max(da / (da - db));
        } else if db < 0.0 {
            hi = hi.min(da / (da - db));
        }
    }
    (hi - lo) * a.distance(b) > tol
}

/// What the end's faces do over a part of the section plane.
enum Over {
    /// A wall stands on the end there ([`Section::ends_on`]).
    Wall,
    /// The faces, the greatest height of any, and whether one rises over the end face
    /// continued.
    Faces(Vec<FaceId>, f64, bool),
}

/// Whether the boundary of `f` somewhere stands higher than `slope` by more than `tol`.
fn climbs_over(
    k: &Kernel,
    b: &Brep,
    section: &Section,
    f: FaceId,
    slope: &Slope,
    tol: f64,
) -> Result<bool> {
    for e in face::p4::edges(b, f, None, false, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let ivl = edge::interval(b, e)?;
        for i in 0..=EDGE_SPANS {
            let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / f64::from(EDGE_SPANS)))?;
            if section.height(p) > slope.height(section.flat(p)) + tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Follows the end's faces over `region` (a convex polygon in the section plane), from
/// `end_face` across the edges that run over it. Of each face only the part of `region` past the
/// edge it is reached across counts. A curved face counts whole, where it is reached across a
/// valley or climbs out of the end face smoothly. A valley past a curved end face is no fold of the
/// end but the foot of a wall (a round notch's, over its floor): the wall carried on ends the blend.
fn faces_over(
    k: &Kernel,
    target: &mut Brep,
    section: &Section,
    region: &[Point3],
    end_face: FaceId,
    supports: &[FaceId],
    tol: f64,
) -> Result<Over> {
    let own = section.slope(k, target, end_face)?;
    if own.is_some_and(|s| !section.ends_on(s.normal)) {
        return Ok(Over::Wall);
    }
    let mut seen: BTreeSet<FaceId> = supports.iter().copied().collect();
    seen.insert(end_face);
    let mut found = vec![end_face];
    let mut top = f64::NEG_INFINITY;
    let mut rises = false;
    let mut front = vec![(end_face, own, region.to_vec())];
    while let Some((f, slope, part)) = front.pop() {
        // no higher than the face goes: a steep one ends before the part does
        let mut face_top = section.top_of(k, target, f)?;
        if let Some(s) = slope {
            let over = part
                .iter()
                .fold(f64::NEG_INFINITY, |t, &q| t.max(s.height(q)));
            face_top = face_top.min(over);
        }
        top = top.max(face_top);
        for e in face::p4::edges(target, f, None, false, None)? {
            let faces = edge::faces(target, e, None)?;
            let Some(&next) = faces.iter().find(|&&g| g != f) else {
                continue;
            };
            if faces.len() != 2 || seen.contains(&next) {
                continue;
            }
            let Some(curve) = edge::curve(target, e)? else {
                continue;
            };
            let ivl = edge::interval(target, e)?;
            let beyond = section.slope(k, target, next)?;
            let spans = if slope.is_some() && beyond.is_some() {
                1
            } else {
                EDGE_SPANS
            };
            let mut points = Vec::new();
            for i in 0..=spans {
                let t = ivl.evaluate(f64::from(i) / f64::from(spans));
                points.push(curve.evaluate_point(k, t)?);
            }
            let runs: Vec<(Point3, Point3)> = points
                .iter()
                .zip(points.iter().skip(1))
                .map(|(&a, &b)| (a, b))
                .filter(|&(a, b)| crosses(&part, section.flat(a), section.flat(b), tol))
                .collect();
            let Some(&(at, _)) = runs.first() else {
                continue;
            };
            let smooth = test_manifold_tangent_rollover(k, target, e, ANG_TOL_RAD)?.0;
            let valley = !smooth && is_concave_edge(k, target, e)?;
            if valley && own.is_none() {
                return Ok(Over::Wall); // a curved end face, carried on under what lies past it
            }
            // a curved face that runs on smoothly out of the end, or the wall at its far side
            let climbs = smooth
                && (slope.is_none() || beyond.is_none())
                && match own {
                    Some(own) => climbs_over(k, target, section, next, &own, tol)?,
                    None => false,
                };
            let Some(to) = beyond else {
                if valley || climbs {
                    for &(a, b) in &runs {
                        let normal = outward_normal_near(k, target, next, a + (b - a) * 0.5)?;
                        if !normal.is_some_and(|n| section.ends_on(n)) {
                            return Ok(Over::Wall);
                        }
                    }
                    rises = true;
                    seen.insert(next);
                    found.push(next);
                    front.push((next, None, part.clone()));
                }
                continue;
            };
            if !section.ends_on(to.normal) {
                if valley || climbs {
                    return Ok(Over::Wall);
                }
                continue;
            }
            let past = match slope {
                Some(from) if !smooth => {
                    let gain = section.gain(&from, &to) * if valley { 1.0 } else { -1.0 };
                    match gain.unitize() {
                        Ok(out) => part_past(&part, section.flat(at), out, tol),
                        Err(_) => part.clone(),
                    }
                }
                _ => part.clone(),
            };
            if past.is_empty() {
                continue;
            }
            rises |= match own {
                Some(own) => past.iter().any(|&q| to.height(q) > own.height(q) + tol),
                None => false,
            };
            seen.insert(next);
            found.push(next);
            front.push((next, Some(to), past));
        }
    }
    Ok(Over::Faces(found, top, rises))
}

/// Whether one of `past`, the faces a blend would run on onto past a valley at its end, belongs to
/// another blend: one of the edges blended with it (`beside`) bounds the face, or ends on it no
/// further from the edge than the blend's `region` reaches, and the run-on would meet that edge's
/// blend with no corner between the two; or the face goes on smoothly from one of the `supports`
/// (the round of an edge blended before), where the blend's rail would leave its face over a smooth
/// edge.
#[allow(clippy::too_many_arguments)] // the End, as `end_faces` holds it
fn meets_another_blend(
    k: &Kernel,
    target: &mut Brep,
    section: &Section,
    region: &[Point3],
    past: &[FaceId],
    supports: &[FaceId],
    beside: &[EdgeId],
    tol: f64,
) -> Result<bool> {
    let reach = region
        .iter()
        .fold(0.0_f64, |r, q| r.max(q.distance(section.origin)));
    for &e in beside {
        if edge::faces(target, e, None)?
            .iter()
            .any(|f| past.contains(f))
        {
            return Ok(true);
        }
        let ends = edge::start_end_vertices(target, e)?;
        for v in [ends.0, ends.1].into_iter().flatten() {
            let at = section.flat(vertex::point(target, v)?);
            if at.distance(section.origin) <= reach + 10.0 * tol
                && vertex::faces(target, v)?.iter().any(|f| past.contains(f))
            {
                return Ok(true);
            }
        }
    }
    for &f in past {
        for e in face::p4::edges(target, f, None, false, None)? {
            if edge::faces(target, e, None)?
                .iter()
                .any(|g| supports.contains(g))
                && test_manifold_tangent_rollover(k, target, e, ANG_TOL_RAD)?.0
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The faces the open end of a convex blend at `v`, the end of `fil_edge`, ends on, and where to
/// cut its sheet where `end_face` meets another in a valley over the blend's section. `None` for a
/// concave blend, for an end a wall stands on ([`Section::ends_on`]) and for one past whose valley
/// another blend lies ([`meets_another_blend`], `beside` the edges blended with this one).
///
/// The section's region is the triangle of the edge and the blend's two rails, which holds what
/// a convex blend takes off. The cut's plane passes over the faces there by the distance between
/// the rails, so the sheet's end stands clear of them. It is halved, as often as it takes, where the
/// rails do not run on so far (those of a circle's edge that leaves little of its turn open) and
/// where the blend, wider there, comes under higher faces. If it does at every height, the cut is
/// the highest one the rails come to. Where one of them comes to none, there is no cut, and the end
/// face is all the blend ends on.
///
/// # Errors
/// Those of the topology walks, the evaluations and the intersections.
#[allow(clippy::too_many_arguments)] // the End, as the sheet's cut holds it
pub(super) fn end_faces(
    k: &Kernel,
    target: &mut Brep,
    fil_edge: EdgeId,
    v: VertexId,
    end_face: FaceId,
    sheet: &Brep,
    sheet_faces: &[FaceId],
    beside: &[EdgeId],
    tol: f64,
) -> Result<Option<EndFaces>> {
    let supports = edge::faces(target, fil_edge, None)?;
    if supports.len() != 2 || supports.contains(&end_face) || is_concave_edge(k, target, fil_edge)?
    {
        return Ok(None);
    }
    let Some(onto) = edge_unit_dir_leaving(k, target, fil_edge, v)? else {
        return Ok(None);
    };
    let section = Section {
        origin: vertex::point(target, v)?,
        away: onto * -1.0,
    };
    let mut rails: Vec<(FaceId, Curve)> = Vec::new();
    for &sf in sheet_faces {
        for e in face::p4::edges(sheet, sf, None, false, None)? {
            if !edge::is_lamina(sheet, e)? {
                continue;
            }
            for &f in &supports {
                if edge_on_surface(k, sheet, e, target, f, 10.0 * tol)? {
                    rails.push((f, edge_curve(k, sheet, e)?));
                }
            }
        }
    }
    // the rails' points at a height, in the section plane, on their way out past the end: `from`
    // are those at the edge's end. A rail on a circle comes back through the height on its far
    // side, and only there where it is not traced far enough on this one
    let feet = |height: f64, from: Option<&[Point3]>| -> Result<Option<Vec<Point3>>> {
        let at = section.origin + section.away * height;
        let plane = Surface::from(Plane::from_normal(at, section.away));
        let domain = plane.natural_uv_domain_with_nurb(k)?;
        let mut feet = Vec::new();
        for (side, &f) in supports.iter().enumerate() {
            let mut nearest: Option<(Point3, &Curve)> = None;
            for (_, rail) in rails.iter().filter(|(on, _)| *on == f) {
                let hit =
                    curve_plane_crossing(k, rail, &plane, &domain, at, section.away, at, tol)?;
                if let Some(p) = hit {
                    if nearest.is_none_or(|(n, _)| p.distance(at) < n.distance(at)) {
                        nearest = Some((p, rail));
                    }
                }
            }
            let Some((on_rail, rail)) = nearest else {
                return Ok(None);
            };
            let p = section.flat(on_rail);
            if let Some(&q) = from.and_then(|from| from.get(side)) {
                let aside = p - q;
                if aside.length() > height.abs() + tol
                    && turned_back(k, rail, on_rail, aside, section.away, tol)?
                {
                    return Ok(None);
                }
            }
            feet.push(p);
        }
        Ok(Some(feet))
    };
    let Some(at_end) = feet(0.0, None)? else {
        return Ok(None);
    };
    // the section's rails with those of a height, each where it stands further from the edge, and
    // whether one does
    let widened = |rails: &[Point3], there: &[Point3]| -> (Vec<Point3>, bool) {
        let off = |p: Point3| p.distance(section.origin);
        let both = rails.iter().zip(there);
        let wider = both.clone().any(|(&near, &far)| off(far) > off(near) + tol);
        let furthest = both.map(|(&near, &far)| if off(far) > off(near) { far } else { near });
        (furthest.collect(), wider)
    };
    let region = |rails: &[Point3]| [&[section.origin], rails].concat();
    let mut at_rails = at_end.clone();
    let mut over = None;
    // at the vertex, then where the end's faces are: a varying round is wider or narrower there
    for _ in 0..PASSES {
        let over_region = faces_over(
            k,
            target,
            &section,
            &region(&at_rails),
            end_face,
            &supports,
            tol,
        )?;
        let Over::Faces(faces, top, rises) = over_region else {
            return Ok(None);
        };
        over = Some((faces, top, rises));
        let Some(there) = feet(top, Some(&at_end))? else {
            break;
        };
        let (rails, wider) = widened(&at_rails, &there);
        at_rails = rails;
        if !wider {
            break;
        }
    }
    let (Some((faces, top, rises)), &[a, b]) = (over, at_rails.as_slice()) else {
        return Ok(None);
    };
    let past = faces.get(1..).unwrap_or_default();
    if rises
        && meets_another_blend(
            k,
            target,
            &section,
            &region(&at_rails),
            past,
            &supports,
            beside,
            tol,
        )?
    {
        return Ok(None);
    }
    let hollow = || {
        holds_a_hollow(
            k,
            target,
            &section,
            &region(&at_rails),
            (fil_edge, end_face),
            (sheet, sheet_faces),
            top,
            tol,
        )
    };
    let cut = if rises && !hollow()? {
        // as high as the rails run, but where the faces under the blend as wide as it is there
        // stay below the cut; the highest of all where they do so nowhere
        let apart = a.distance(b);
        let mut lift = apart;
        let mut highest = None;
        loop {
            if let Some(there) = feet(top + lift, Some(&at_end))? {
                highest.get_or_insert(lift);
                let (rails, _) = widened(&at_rails, &there);
                let under = faces_over(
                    k,
                    target,
                    &section,
                    &region(&rails),
                    end_face,
                    &supports,
                    tol,
                );
                if matches!(under, Ok(Over::Faces(_, t, _)) if t + CLEARANCE * tol <= top + lift) {
                    highest = Some(lift);
                    break;
                }
            }
            lift *= 0.5;
            if lift < CLEARANCE * tol {
                break;
            }
        }
        let Some(over) = highest else {
            // the sheet ends under those faces: only the end face can cut it
            let faces = vec![end_face];
            return Ok(Some(EndFaces { faces, cut: None }));
        };
        Some(ValleyCut {
            at: section.origin + section.away * (top + over),
            away: section.away,
        })
    } else {
        None
    };
    Ok(Some(EndFaces { faces, cut }))
}

/// Whether a rail that stands `aside` of its place at the edge's end, `away` from it, has turned
/// back at its point `p`: it still moves aside while it falls, or back while it climbs.
fn turned_back(
    k: &Kernel,
    rail: &Curve,
    p: Point3,
    aside: Vec3,
    away: Vec3,
    tol: f64,
) -> Result<bool> {
    let span = rail.natural_interval();
    let foot = rail.drop_point(k, &span, p, None, tol, None, SolverOperation::Minimize)?;
    if !foot.success {
        return Ok(true);
    }
    let run = rail.evaluate(k, foot.parameter, 1, true, true)?;
    Ok(run
        .get(1)
        .is_none_or(|along| along.dot(aside) * along.dot(away) < 0.0))
}

/// The shell of `f` on the side of the void; `None` for a face of a sheet inside the material.
fn void_shell(b: &Brep, f: FaceId) -> Result<Option<ShellId>> {
    Ok(match void_faceuse(b, f)? {
        Some(side) => b.faceuse(side)?.shell,
        None => None,
    })
}

/// Whether a hollow of the body may lie wholly in what the blend takes off and reach past the end
/// face continued: the box of its walls (a shell other than the end face's own) lies in that of the
/// blend, and meets that of `region` (in the section plane) between the end face and the height
/// `top`. Taken off with its surroundings, such a hollow would leave its walls outside the body. So
/// the end is cut by its end face, and what lies past the valley stays where the end cannot be
/// carried on to it ([`crate::blend::end_past_corner`]).
#[allow(clippy::too_many_arguments)] // the End, as `end_faces` holds it
fn holds_a_hollow(
    k: &Kernel,
    target: &Brep,
    section: &Section,
    region: &[Point3],
    (fil_edge, end_face): (EdgeId, FaceId),
    (sheet, sheet_faces): (&Brep, &[FaceId]),
    top: f64,
    tol: f64,
) -> Result<bool> {
    let box_of = |b: &Brep, f| crate::query::face::p1::calculate_bounding_box(k, b, f, false);
    let own = void_shell(target, end_face)?;
    let mut hollows: BTreeMap<ShellId, Extent3d> = BTreeMap::new();
    for f in crate::topology::brep::p1::faces(target, None)? {
        let Some(shell) = void_shell(target, f)?.filter(|&shell| Some(shell) != own) else {
            continue;
        };
        let walls = hollows.entry(shell).or_default();
        *walls = walls.union(&box_of(target, f)?);
    }
    if hollows.is_empty() {
        return Ok(false);
    }
    let slope = section.slope(k, target, end_face)?;
    let mut past = Extent3d::new();
    for &q in region {
        let from = slope.as_ref().map_or(0.0, |s| s.height(q)).min(0.0);
        past.add_point(q + section.away * from);
        past.add_point(q + section.away * top);
    }
    let only_box = BoundingBoxRequest {
        normal: true,
        ..BoundingBoxRequest::default()
    };
    let along =
        crate::query::edge::calculate_bounding_box(k, target, fil_edge, only_box, false)?.normal;
    let mut taken = along.map_or(past, |edge| past.union(&edge));
    for &f in sheet_faces {
        taken = taken.union(&box_of(sheet, f)?);
    }
    Ok(hollows
        .values()
        .any(|walls| walls.is_contained_by(&taken, tol) && !walls.are_disjoint(&past, tol)))
}

/// Whether a side edge of an end of a blend past it, followed from the edge's end `v` along
/// `support` (one of the blended edge's faces) no further than `width` from the edge, comes to a
/// valley between two of the end's faces, or to a curved face that one runs on into smoothly (which
/// may climb). `end_face` is the one at `v`. A valley under the blend
/// that starts at neither side stands within one of the end's faces.
fn valley_at_a_side(
    k: &Kernel,
    target: &mut Brep,
    section: &Section,
    v: VertexId,
    end_face: FaceId,
    support: FaceId,
    width: f64,
) -> Result<bool> {
    let mut at = v;
    let mut last: Option<EdgeId> = None;
    for _ in 0..SIDES {
        let mut side = None;
        for e in vertex::edges(target, at, Some(support))? {
            let first = last.is_none() && !edge::faces(target, e, None)?.contains(&end_face);
            if Some(e) != last && !first {
                side = Some(e);
                break;
            }
        }
        let Some(side) = side else {
            return Ok(false);
        };
        let Some(next) = edge::other_vertex(target, side, Some(at))? else {
            return Ok(false);
        };
        if next == v
            || section
                .flat(vertex::point(target, next)?)
                .distance(section.origin)
                >= width
        {
            return Ok(false);
        }
        for e in vertex::edges(target, next, None)? {
            let faces = edge::faces(target, e, None)?;
            if faces.contains(&support) {
                continue;
            }
            let may_rise = if test_manifold_tangent_rollover(k, target, e, ANG_TOL_RAD)?.0 {
                let mut curved = false;
                for f in faces {
                    curved |= section.slope(k, target, f)?.is_none();
                }
                curved
            } else {
                is_concave_edge(k, target, e)?
            };
            if may_rise {
                return Ok(true);
            }
        }
        at = next;
        last = Some(side);
    }
    Ok(true)
}

/// What a blend's size fixes, at its largest on the edge.
#[derive(Debug, Clone, Copy)]
pub(super) enum BlendSize {
    /// The radius of its ball.
    Radius(f64),
    /// The distance between its rails.
    Chord(f64),
    /// The distance of its rails from the edge.
    Setback(f64),
}

/// How far past its ends the trace of a convex blend of `fil_edge` of the size `size` has to run
/// for its sheet to reach the cut of an end past a valley ([`end_faces`]); 0 where no end has one.
/// `beside` are the edges blended with it.
///
/// Before the trace there are no rails: a ball's lie `radius / tan(t / 2)` from the edge on the
/// faces, `t` the angle between them there. Twice the cut's height is asked, as of the
/// other reaches along the edge: a varying round's rails may stand wider at the cut.
///
/// # Errors
/// Those of the topology walks and the evaluations.
pub(super) fn reach_past_valleys(
    k: &Kernel,
    target: &mut Brep,
    fil_edge: EdgeId,
    size: BlendSize,
    beside: &[EdgeId],
) -> Result<f64> {
    let supports = edge::faces(target, fil_edge, None)?;
    let &[f0, f1] = supports.as_slice() else {
        return Ok(0.0);
    };
    if edge::is_closed(target, fil_edge)? || is_concave_edge(k, target, fil_edge)? {
        return Ok(0.0);
    }
    let tol = target.tolerance();
    let mut reach = 0.0_f64;
    let ends = edge::start_end_vertices(target, fil_edge)?;
    for v in [ends.0, ends.1].into_iter().flatten() {
        let Some(onto) = edge_unit_dir_leaving(k, target, fil_edge, v)? else {
            continue;
        };
        let section = Section {
            origin: vertex::point(target, v)?,
            away: onto * -1.0,
        };
        let normals = (
            outward_normal_near(k, target, f0, section.origin)?,
            outward_normal_near(k, target, f1, section.origin)?,
        );
        let (Some(n0), Some(n1)) = normals else {
            continue;
        };
        // from the edge onto each face, away from the other's outward side
        let into = |own: Vec3, other: Vec3| -> Option<Vec3> {
            let along = own.cross(section.away).unitize().ok()?;
            Some(if along.dot(other) > 0.0 {
                along * -1.0
            } else {
                along
            })
        };
        let (Some(d0), Some(d1)) = (into(n0, n1), into(n1, n0)) else {
            continue;
        };
        let cos = d0.dot(d1);
        let width = match size {
            BlendSize::Radius(radius) => radius * ((1.0 + cos) / (1.0 - cos)).sqrt(),
            BlendSize::Chord(chord) => chord / (d0 - d1).length(),
            BlendSize::Setback(setback) => setback,
        };
        if !width.is_finite() || width <= tol {
            continue;
        }
        let region = [
            section.origin,
            section.origin + d0 * width,
            section.origin + d1 * width,
        ];
        for end_face in vertex::faces(target, v)? {
            if supports.contains(&end_face) {
                continue;
            }
            let looked_into = face::p2::loops(target, end_face, false, None)?.len() > 1
                || valley_at_a_side(k, target, &section, v, end_face, f0, width)?
                || valley_at_a_side(k, target, &section, v, end_face, f1, width)?;
            if !looked_into {
                continue;
            }
            let over = faces_over(k, target, &section, &region, end_face, &supports, tol)?;
            if let Over::Faces(faces, top, true) = over {
                let past = faces.get(1..).unwrap_or_default();
                if meets_another_blend(k, target, &section, &region, past, &supports, beside, tol)?
                {
                    continue;
                }
                let height = top + (d0 - d1).length() * width;
                reach = reach.max(2.0 * height);
            }
        }
    }
    Ok(reach)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The face reaches 1 up while its edges stay at 0: a sheet cut at their height would end in it.
    #[test]
    fn the_top_of_a_face_that_bulges_between_its_edges_is_over_the_bulge() {
        let (k, b, face) = crate::blend::contact_crossings::tests::face_bulging_between_its_edges();
        let section = Section {
            origin: Point3::default(),
            away: Vec3::new(0.0, 0.0, 1.0),
        };
        let top = section.top_of(&k, &b, face).unwrap();
        assert!((1.0..=2.0 + 1e-3).contains(&top), "{top}");
    }

    /// An edge up z, its end at 7, and a chamfer whose line runs from (3, 0) to (0, 4) there and
    /// twice as far out at 0: x / 3 + y / 4 = 2 - z / 7. The box is one of a blend that runs from
    /// z = 0 to 7. In it the end may take a point past the line at 7. Over it, the line at the
    /// point's own height counts; beside it, nothing is its own. A band that never comes to the
    /// end takes nothing.
    #[test]
    fn an_end_takes_what_lies_over_its_section_at_that_height() {
        let k = Kernel::default();
        let v = Vec3::new;
        let edge = Curve::from(crate::curve::line::Line::from_points(
            Point3::default(),
            Point3::new(0.0, 0.0, 7.0),
            3,
        ));
        let slant = Plane::from_normal(
            Point3::new(3.0, 0.0, 7.0),
            v(1.0 / 3.0, 0.25, 1.0 / 7.0).unitize().unwrap(),
        );
        let uv = Extent2d::from_points(Point2::new(-20.0, -20.0), Point2::new(20.0, 20.0));
        let end = |comes: Option<bool>| OwnEnd {
            faces: BTreeSet::new(),
            at: Point3::new(0.0, 0.0, 7.0),
            way: v(0.0, 0.0, -1.0),
            edge: &edge,
            comes,
            band: vec![(Surface::from(slant.clone()), uv)],
        };
        let mut reach = Extent3d::new();
        for p in [Point3::default(), Point3::new(6.0, 8.0, 7.0)] {
            reach = reach.union(&Extent3d::from_point(p));
        }
        for (p, own) in [
            ([5.0, 1.0, 1.0], true),
            ([3.0, 4.0, 7.0], true),
            // at 8.4 the line is x / 3 + y / 4 = 0.8
            ([0.0, 0.0, 8.4], true),
            ([1.1, 1.7, 8.4], true),
            ([1.2, 1.7, 8.4], false),
            ([3.0, 0.0, 8.4], false),
            ([-1.0, 2.0, 7.0], false),
        ] {
            let p = Point3::new(p[0], p[1], p[2]);
            let takes = |comes| end(comes).may_take(&k, &reach, p, 1e-6).unwrap();
            assert_eq!((takes(Some(true)), takes(None)), (own, own), "{p:?}");
            assert!(!takes(Some(false)), "{p:?}");
        }
    }
}
