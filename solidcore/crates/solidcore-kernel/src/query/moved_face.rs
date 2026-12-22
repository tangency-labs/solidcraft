//! Whether a face moved off its surface would run through the rest of its body.
//!
//! What a face sweeps on its way is bounded by the surface it leaves, the surface it reaches and,
//! where these part from each other at its edges, nothing: its edges stay. The faces of a valid body do
//! not run through the one it leaves. So another face reaches into what is swept in one of two ways:
//! it meets the surface reached ([`crosses`]), or it lies in it whole, with every face joined to it
//! ([`swallows`]: a hollow, or another lump). Both are asked of every face. A few ways followed as rays
//! ([`a_way_meets`]) come first: they find most of what is met, at little cost.
//!
//! Faces are told apart by proof: the surface reached lies, span by span, in the hull of its control
//! points, so a face on one side of a span's hull, or whose box misses the box of it, does not meet that
//! span. What is left is intersected ([`intersect_faces`], as a boolean does), on the part of the
//! surface that is left. A face on the surface the moved one leaves is not asked: a point off that
//! surface is not on it, and one that did not move is still the moved face's own.

use std::collections::BTreeMap;

use crate::error::intersect::IntersectFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::api_intersectors::{intersect_faces, FaceBodies};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::geom::Rectangle;
use crate::nurbs::knots::Side;
use crate::nurbs::srf_basic::Surface;
use crate::nurbs::srf_tool::p1::extract_patch;
use crate::query::brep::{face_hits_kept, KeptRays, Ray};
use crate::surface::surface::{Surface as FaceSurface, SurfaceKind};
use crate::topology::brep::sheet::sheet_of;
use crate::topology::brep::validation::crossing::{face_box, face_plane};
use crate::topology::edge as tedge;
use crate::topology::face::p2 as fp2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "query::moved_face_meets";

/// The most points along each parameter whose way is followed.
const MOST: usize = 40;

/// Whether face `f` of `b`, flat or cylindrical and on `from`, moved to `to` (a surface on the same box, `f`'s edges on its
/// sides still), meets any other face of `b` on its way ([the module](self)): it would run through
/// another side of the body, touch it, or go past a hollow or another lump. `points` along each
/// parameter are the ways looked at first.
///
/// # Errors
/// `InvalidInput` for a face neither flat nor cylindrical; `Cancelled` when `k` is cancelled; those of the evaluation, of the rays and of the intersections: a
/// face that could not be told apart is never taken as clear.
pub fn moved_face_meets(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    from: &Surface,
    to: &Surface,
    points: [usize; 2],
) -> Result<bool> {
    Ok(a_way_meets(k, b, from, to, points)?
        || crosses(k, b, f, from, to)?
        || swallows(k, b, f, from, to)?)
}

/// A span of a surface: its box of parameters, and its control points, whose hull holds it.
struct Span {
    at: Rectangle,
    points: Vec<Vec3>,
    bbox: Extent3d,
}

/// The spans of `s`, a polynomial surface.
fn spans(s: &Surface) -> Result<Vec<Span>> {
    let net: Vec<Vec<Vec3>> = s
        .rows()
        .map(|row| row.iter().map(|p| Vec3::new(p.x, p.y, p.z)).collect())
        .collect();
    let (p, q) = s.degrees();
    // each knot span that is not empty, with the index of its first control point
    let along = |knots: &[f64], degree: usize| -> Vec<(f64, f64, usize)> {
        knots
            .iter()
            .zip(knots.iter().skip(1))
            .enumerate()
            .filter(|(_, (a, b))| a < b)
            .filter_map(|(i, (&a, &b))| Some((a, b, i.checked_sub(degree)?)))
            .collect()
    };
    let (us, vs) = (along(s.u_knots(), p), along(s.v_knots(), q));
    let mut out = Vec::new();
    for &(ul, ur, i) in &us {
        for &(vb, vt, j) in &vs {
            let points: Vec<Vec3> = net
                .iter()
                .skip(i)
                .take(p + 1)
                .flat_map(|row| row.iter().skip(j).take(q + 1).copied())
                .collect();
            let (Some(&first), true) = (points.first(), points.len() == (p + 1) * (q + 1)) else {
                return Err(SolidError::invalid_input(OP, "a net short of its knots"));
            };
            let mut bbox = Extent3d::from_points(first, first);
            for &x in &points {
                bbox.add_point(x);
            }
            out.push(Span {
                at: Rectangle { ul, ur, vb, vt },
                points,
                bbox,
            });
        }
    }
    Ok(out)
}

/// Whether two boxes reach into each other by more than `by` along every axis (below 0: come within
/// `-by` of each other).
fn overlap(a: &Extent3d, b: &Extent3d, by: f64) -> bool {
    (0..3).all(|i| a.max_at(i) - b.min_at(i) > by && b.max_at(i) - a.min_at(i) > by)
}

/// How far `p` is from `s`, a plane or a cylinder carried on past its face.
fn off(plane: Option<(Point3, Vec3)>, s: &FaceSurface, p: Point3) -> Result<f64> {
    if let Some((at, n)) = plane {
        return Ok((p - at).dot(n).abs());
    }
    // exact on a cylinder
    match s.kind() {
        SurfaceKind::Cone(c) if c.is_cylinder() => c.distance_lower_bound(p),
        _ => None,
    }
    .ok_or_else(|| SolidError::invalid_input(OP, "a face neither flat nor cylindrical"))
}

/// Whether another face of `b` meets `to` where it has left the surface of `f`. Where it has not, it is
/// `f` still, which no other face meets but at its edges: a round that runs smoothly into `f` lies
/// within tolerance of both a little way in from the edge they share.
fn crosses(k: &mut Kernel, b: &Brep, f: FaceId, from: &Surface, to: &Surface) -> Result<bool> {
    let clearance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let own = face_edges(b, f)?;
    let mut reached = spans(to)?;
    let mut all = spans(from)?;
    all.append(&mut spans(to)?);
    let Some(region) = all.iter().map(|s| s.bbox).reduce(|a, b| a.union(&b)) else {
        return Ok(false);
    };
    // a span that did not move is the face's own still
    let still = spans(from)?;
    if still.len() == reached.len() {
        let moved: Vec<bool> = reached
            .iter()
            .zip(&still)
            .map(|(a, b)| a.points != b.points)
            .collect();
        let mut keep = moved.into_iter();
        reached.retain(|_| keep.next().unwrap_or(true));
    }
    let base = fp2::surface(b, f)?
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without its surface"))?;
    let flat = face_plane(b, f)?;
    let mut copy: Option<Brep> = None;
    let mut failed: Option<SolidError> = None;
    for &g in b.face_list() {
        k.check_cancelled(OP)?;
        if g == f {
            continue;
        }
        let on = fp2::surface(b, g)?;
        if let Some(on) = on {
            if base.same_analytic_surface(on, clearance, &region) == Some(true) {
                continue;
            }
        }
        let shares = face_edges(b, g)?.iter().any(|e| own.contains(e));
        // a face that shares an edge meets the surface there: only one that reaches in is asked
        let by = if shares { clearance } else { -clearance };
        let bbox = face_box(k, b, g)?;
        let plane = face_plane(b, g)?;
        let near = |s: &&Span| {
            bbox.as_ref().is_none_or(|x| overlap(&s.bbox, x, by))
                && plane.is_none_or(|(at, n)| {
                    let off = s.points.iter().map(|&p| (p - at).dot(n));
                    let (lo, hi) = off.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                        (lo.min(d), hi.max(d))
                    });
                    lo < -by && hi > by
                })
        };
        let Some(part) = reached
            .iter()
            .filter(near)
            .map(|s| s.at)
            .reduce(|a, b| Rectangle {
                ul: a.ul.min(b.ul),
                ur: a.ur.max(b.ur),
                vb: a.vb.min(b.vb),
                vt: a.vt.max(b.vt),
            })
        else {
            continue;
        };
        let patch = BSplineSurface::from_gw_nurb(&extract_patch(to, part)?);
        let (mut sheet, faces) = sheet_of(k, FaceSurface::from(patch), &[], &[], b.tolerance())?;
        let Some(&(piece, _)) = faces.first() else {
            return Err(SolidError::invalid_input(OP, "a sheet with no face"));
        };
        let copy = match &mut copy {
            Some(c) => c,
            None => copy.insert(b.clone_for_trial_keeping_definitions()?),
        };
        let met = match intersect_faces(k, FaceBodies::Two(&mut sheet, copy), piece, g, true) {
            Ok(met) => met,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) if e.intersect_failure() == Some(&IntersectFailure::NoIntersection) => continue,
            Err(e) => {
                failed.get_or_insert(e);
                continue;
            }
        };
        let mut at = met.points.unwrap_or_default();
        for c in &met.curves {
            let ivl = c.natural_interval();
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = ivl.min() + (ivl.max() - ivl.min()) * t;
                at.extend(c.evaluate(k, t, 0, false, false)?.first());
            }
        }
        for p in at {
            if off(flat, &base, p)? > clearance {
                return Ok(true);
            }
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(false),
    }
}

/// Whether faces of `b` joined to each other but not to `f` lie between `from` and `to`, given that
/// none of them meets either: one point of them tells. The two surfaces close round what is swept, so
/// a ray from a point in it leaves it through them an odd number of times.
fn swallows(k: &mut Kernel, b: &Brep, f: FaceId, from: &Surface, to: &Surface) -> Result<bool> {
    let mut region: Option<Extent3d> = None;
    for s in [from, to] {
        for s in spans(s)? {
            region = Some(region.map_or(s.bbox, |r| r.union(&s.bbox)));
        }
    }
    let Some(region) = region else {
        return Ok(false);
    };
    let mut by_edge: BTreeMap<EdgeId, Vec<FaceId>> = BTreeMap::new();
    let mut left: Vec<FaceId> = Vec::new();
    for &g in b.face_list() {
        left.push(g);
        for e in face_edges(b, g)? {
            by_edge.entry(e).or_default().push(g);
        }
    }
    let joined = |first: FaceId| -> Result<Vec<FaceId>> {
        let mut found = vec![first];
        let mut next = vec![first];
        while let Some(g) = next.pop() {
            for e in face_edges(b, g)? {
                for &h in by_edge.get(&e).into_iter().flatten() {
                    if !found.contains(&h) {
                        found.push(h);
                        next.push(h);
                    }
                }
            }
        }
        Ok(found)
    };
    let mine = joined(f)?;
    left.retain(|g| !mine.contains(g));
    let mut sheets: Option<[(Brep, KeptRays); 2]> = None;
    while let Some(&g) = left.first() {
        k.check_cancelled(OP)?;
        let group = joined(g)?;
        left.retain(|h| !group.contains(h));
        let p = a_point(k, b, g)?;
        if !overlap(&region, &Extent3d::from_points(p, p), 0.0) {
            continue;
        }
        let sheets = if let Some(s) = &mut sheets {
            s
        } else {
            let mut sheet = |s: &Surface| -> Result<(Brep, KeptRays)> {
                let on = FaceSurface::from(BSplineSurface::from_gw_nurb(s));
                let (sheet, _) = sheet_of(k, on, &[], &[], b.tolerance())?;
                Ok((sheet, KeptRays::default()))
            };
            sheets.insert([sheet(from)?, sheet(to)?])
        };
        // no direction a flat, a ruling or a row of points is likely to run along
        let ray = Ray::new(p, Vec3::new(0.523_7, 0.337_1, 0.782_3))?;
        let mut passed = 0_usize;
        for (sheet, kept) in sheets {
            passed += face_hits_kept(k, sheet, ray, kept)?
                .iter()
                .filter(|h| h.distance > 0.0)
                .count();
        }
        if passed % 2 == 1 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A point of face `g`: an end of an edge, or for a face with none (a closed surface) one in the
/// middle of its surface.
fn a_point(k: &Kernel, b: &Brep, g: FaceId) -> Result<Point3> {
    for e in face_edges(b, g)? {
        if let Some(c) = tedge::curve(b, e)? {
            let at = tedge::interval(b, e)?.min();
            if let Some(&p) = c.evaluate(k, at, 0, false, false)?.first() {
                return Ok(p);
            }
        }
    }
    let on = fp2::surface(b, g)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without its surface"))?;
    on.evaluate_point(k, on.natural_uv_domain_with_nurb(k)?.mid())
}

/// Whether one of the ways followed from `from` to `to` meets a face of `b`.
///
/// Each point goes straight from its place on `from` to its place on `to`, and the way is followed
/// as a ray ([`face_hits_kept`]) against every face. `points` along each parameter are looked at,
/// in at most [`MOST`] by [`MOST`] blocks, and the ray is that of the point of the block that goes
/// farthest: where the face reaches deepest. It is a sample: a part of the body narrower than a block,
/// between two of the ways, is not seen.
fn a_way_meets(
    k: &Kernel,
    b: &mut Brep,
    from: &Surface,
    to: &Surface,
    points: [usize; 2],
) -> Result<bool> {
    let clearance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let number = |n: usize| {
        u32::try_from(n)
            .map(f64::from)
            .map_err(|_| SolidError::invalid_input(OP, "a count past the kernel's"))
    };
    let [nu, nv] = points;
    let (fu, fv) = (number(nu.max(1))?, number(nv.max(1))?);
    let place = |s: &Surface, a: f64, c: f64| {
        let at = s.parameter_bounds();
        s.eval(
            at.ul + (at.ur - at.ul) * a,
            at.vb + (at.vt - at.vb) * c,
            Side::Left,
            Side::Left,
        )
    };
    let block = |n: usize| n.div_ceil(MOST).max(1);
    let (bu, bv) = (block(nu), block(nv));
    let mut kept = KeptRays::default();
    for i0 in (0..nu).step_by(bu) {
        for j0 in (0..nv).step_by(bv) {
            k.check_cancelled(OP)?;
            let mut deepest: Option<(Vec3, Vec3, f64)> = None;
            for i in i0..(i0 + bu).min(nu) {
                for j in j0..(j0 + bv).min(nv) {
                    // the middles of a grid of cells: never on the face's sides
                    let (a, c) = ((number(i)? + 0.5) / fu, (number(j)? + 0.5) / fv);
                    let p = place(from, a, c)?;
                    let way = place(to, a, c)? - p;
                    let far = way.length();
                    if deepest.is_none_or(|(_, _, d)| far > d) {
                        deepest = Some((p, way, far));
                    }
                }
            }
            let Some((p, way, far)) = deepest.filter(|(_, _, far)| *far > clearance) else {
                continue;
            };
            let hits = face_hits_kept(k, b, Ray::new(p, way)?, &mut kept)?;
            if hits
                .iter()
                .any(|h| h.distance > clearance && h.distance <= far + clearance)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
