//! Whether a swept solid runs into itself: an edge of the solid that passes through a face it
//! does not bound, away from its own ends. A sweep whose path comes back past its start can
//! carry its start section into the returning tube, and its walls cross there though each face
//! is sound and the solid's check passes.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`an_end_edge_pierces_a_face`] | (none) |
//!
//! Deviations: none (new code). Only edge and face pairs whose boxes overlap are solved
//! (`intersect::api_intersectors::intersect_curve_face`).

use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::query::api_queries::{edge_bounding_box, face_bounding_box};
use crate::topology::{Brep, EdgeId, FaceId};
use crate::Result;

/// Whether an edge of one of the sweep's end sections (an edge of `body` lying in the plane of the
/// profile `profile` placed by `start`, or by `end`) meets a face of `b` it shares no vertex with,
/// or any edge meets an end section's face it shares no vertex with (not upstream). In a solid whose faces do not cross, an edge meets only faces it bounds or
/// shares a vertex with, at that vertex; a meeting with any other face is a face passing through
/// the edge, so the faces cross (a disc swept leaning along a path that comes back behind its
/// start, its start cap's rim through the returning tube, found by SCX's truth catalogue). Where
/// the path does not come back within reach of an end ([`path_comes_back`]) nothing is solved. Only
/// the end sections' edges are tested, against the faces whose boxes, widened by the solve's
/// tolerance, overlap theirs: the faces near an end, cheaply. `false` for a profile that spans no
/// plane. Only a meeting found refuses: a test that gives up (a solve, a query or a copy that
/// fails, runs out of fuel or is not certified) decides nothing, and the answer is `false`, the
/// solid kept as the sweep made it.
///
/// # Errors
///
/// [`crate::error::SolidError::Cancelled`] alone: the caller's stop, passed on.
pub fn an_end_edge_pierces_a_face(
    k: &mut Kernel,
    body: &Brep,
    profile: &[crate::curve::curve::Curve],
    path: &[crate::curve::curve::Curve],
    start: &crate::math::Transform,
    end: &crate::math::Transform,
) -> Result<bool> {
    match pierces(k, body, profile, path, start, end) {
        Err(e) if matches!(e, crate::error::SolidError::Cancelled { .. }) => Err(e),
        Err(_) => Ok(false),
        found => found,
    }
}

/// [`an_end_edge_pierces_a_face`], every failure of its tests as it is.
fn pierces(
    k: &mut Kernel,
    body: &Brep,
    profile: &[crate::curve::curve::Curve],
    path: &[crate::curve::curve::Curve],
    start: &crate::math::Transform,
    end: &crate::math::Transform,
) -> Result<bool> {
    let near = (10.0 * body.tolerance()).max(2e-3);
    let Some((origin, normal)) = profile_plane(k, profile)? else {
        return Ok(false);
    };
    if !path_comes_back(k, profile, path, [start, end], near)? {
        return Ok(false);
    }
    // the solves classify on the B-rep: a copy, made only now
    let mut copy = crate::topology::brep::p3::brep_copy(k, body)?;
    let b = &mut copy;
    let k: &Kernel = k;
    let planes = [start, end].map(|m| {
        let o = moved(m, origin);
        let n = moved(m, origin + normal) - o;
        (o, n)
    });
    let faces = crate::topology::brep::p1::faces(b, None)?;
    let mut boxes: Vec<(FaceId, Extent3d, Vec<crate::topology::VertexId>)> = Vec::new();
    for &f in &faces {
        boxes.push((f, face_bounding_box(k, b, f, false)?, Vec::new()));
    }
    for e in crate::topology::brep::p1::edges(b, None)? {
        let vs: Vec<_> = crate::topology::edge::vertices(b, e, None)?
            .into_iter()
            .flatten()
            .collect();
        for f in crate::topology::edge::faces(b, e, None)? {
            if let Some((_, _, fv)) = boxes.iter_mut().find(|(g, _, _)| *g == f) {
                fv.extend(vs.iter().copied());
            }
        }
    }
    // the edges lying in an end section's plane
    let edges = crate::topology::brep::p1::edges(b, None)?;
    let mut in_end = Vec::new();
    for &e in &edges {
        let Some(c) = crate::topology::edge::create_trimmed_nurbs_curve(k, b, e)? else {
            in_end.push(false);
            continue;
        };
        let interval = c.natural_interval();
        let mut points = Vec::new();
        for f in [0.0, 0.5, 1.0] {
            points
                .push(c.evaluate_point(k, interval.min() + f * (interval.max() - interval.min()))?);
        }
        in_end.push(planes.iter().any(|(o, n)| {
            let len = n.length();
            len > 0.0
                && points
                    .iter()
                    .all(|p| ((*p - *o).dot(*n) / len).abs() <= near)
        }));
    }
    // the end sections' faces: every edge of them in an end section's plane
    let mut cap = vec![true; boxes.len()];
    for (&e, &end_edge) in edges.iter().zip(&in_end) {
        if !end_edge {
            for f in crate::topology::edge::faces(b, e, None)? {
                if let Some(i) = boxes.iter().position(|(g, _, _)| *g == f) {
                    if let Some(c) = cap.get_mut(i) {
                        *c = false;
                    }
                }
            }
        }
    }
    for (&e, &end_edge) in edges.iter().zip(&in_end) {
        let vs: Vec<_> = crate::topology::edge::vertices(b, e, None)?
            .into_iter()
            .flatten()
            .collect();
        // an end section's edge against every face, any other edge against the end faces
        let others: Vec<(FaceId, Extent3d)> = boxes
            .iter()
            .zip(&cap)
            .filter(|((_, _, fv), &is_cap)| {
                (end_edge || is_cap) && !fv.iter().any(|v| vs.contains(v))
            })
            .map(|((f, bx, _), _)| (*f, *bx))
            .collect();
        if !others.is_empty() && edge_pierces(k, b, e, &others, near)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the path may come back within reach of either end section (not upstream): the swept
/// solid lies within the profile's reach `r` (its farthest point from its middle) of the path,
/// so a part of it far along the path can meet an end section only where the path comes within
/// `2 r` of that section's middle. Each path curve is read at [`PATH_STEPS`] steps; a step's
/// point counts once it lies more than `2 r` along the path from the end, and the path comes back
/// where such a point lies within `2 r` plus the step's length (the most the path can come nearer
/// between two steps) and `near` of the end's middle. `true` where it cannot tell (no points).
fn path_comes_back(
    k: &Kernel,
    profile: &[crate::curve::curve::Curve],
    path: &[crate::curve::curve::Curve],
    ends: [&crate::math::Transform; 2],
    near: f64,
) -> Result<bool> {
    use crate::math::Vec3;
    let mut on_profile: Vec<Vec3> = Vec::new();
    for c in profile {
        let (t0, t1) = stretch(c);
        for i in 0..=STEPS {
            on_profile.push(c.evaluate_point(k, t0 + (t1 - t0) * (i as f64 / STEPS as f64))?);
        }
    }
    let count = on_profile.len() as f64;
    if count == 0.0 {
        return Ok(true);
    }
    let middle = on_profile
        .iter()
        .fold(Vec3::new(0.0, 0.0, 0.0), |a, p| a + *p)
        * (1.0 / count);
    let reach = on_profile
        .iter()
        .map(|p| (*p - middle).length())
        .fold(0.0_f64, f64::max);
    let mut along: Vec<Vec3> = Vec::new();
    for c in path {
        let (t0, t1) = stretch(c);
        for i in 0..=PATH_STEPS {
            along.push(c.evaluate_point(k, t0 + (t1 - t0) * (i as f64 / PATH_STEPS as f64))?);
        }
    }
    if along.len() < 2 {
        return Ok(true);
    }
    let step = along
        .windows(2)
        .map(|w| match w {
            [p, q] => (*q - *p).length(),
            _ => 0.0,
        })
        .fold(0.0_f64, f64::max);
    let clear = 2.0 * reach;
    for (m, forward) in [(ends[0], true), (ends[1], false)] {
        let c = moved(m, middle);
        let order: Vec<Vec3> = if forward {
            along.clone()
        } else {
            along.iter().rev().copied().collect()
        };
        let mut gone = 0.0_f64;
        let mut prev: Option<Vec3> = None;
        for p in order {
            if let Some(q) = prev {
                gone += (p - q).length();
            }
            prev = Some(p);
            if gone > clear && (p - c).length() <= clear + step + near {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Points on each path curve for [`path_comes_back`]: each curve at this many steps.
const PATH_STEPS: usize = 32;

/// The plane of `profile` as given: a point on it and its Newell normal over [`STEPS`] steps of
/// each curve; `None` where it spans none.
fn profile_plane(
    k: &Kernel,
    profile: &[crate::curve::curve::Curve],
) -> Result<Option<(crate::math::Vec3, crate::math::Vec3)>> {
    use crate::math::Vec3;
    let mut n = Vec3::new(0.0, 0.0, 0.0);
    let mut first = None;
    for c in profile {
        let (t0, t1) = stretch(c);
        let mut prev: Option<Vec3> = None;
        for i in 0..=STEPS {
            let t = t0 + (t1 - t0) * (i as f64 / STEPS as f64);
            let p = c.evaluate_point(k, t)?;
            first.get_or_insert(p);
            if let Some(q) = prev {
                n += Vec3::new(
                    (q.y - p.y) * (q.z + p.z),
                    (q.z - p.z) * (q.x + p.x),
                    (q.x - p.x) * (q.y + p.y),
                );
            }
            prev = Some(p);
        }
    }
    let (Some(o), Ok(n)) = (first, n.unitize()) else {
        return Ok(None);
    };
    Ok(Some((o, n)))
}

/// Points on each profile curve: each curve at this many steps of its parameter.
const STEPS: usize = 16;

/// A curve's own stretch: a line's step interval (its natural interval is unbounded), else its
/// natural interval (a conic's step interval is in degrees, not its parameter).
fn stretch(c: &crate::curve::curve::Curve) -> (f64, f64) {
    use crate::curve::curve::CurveKind;
    let d = match c.kind() {
        CurveKind::Line(l) => l.step_interval(),
        _ => c.natural_interval(),
    };
    (d.min(), d.max())
}

/// `p` moved by the affine map `m` (rows the images of the axes, row 3 the translation).
fn moved(m: &crate::math::Transform, p: crate::math::Vec3) -> crate::math::Vec3 {
    let r = |i: usize| m.m.get(i).map_or([0.0; 4], |row| *row);
    let (x, y, z, t) = (r(0), r(1), r(2), r(3));
    crate::math::Vec3::new(
        p.x * x[0] + p.y * y[0] + p.z * z[0] + t[0],
        p.x * x[1] + p.y * y[1] + p.z * z[1] + t[1],
        p.x * x[2] + p.y * y[2] + p.z * z[2] + t[2],
    )
}

/// Whether edge `e` meets one of `boxes`' faces away from its own ends (farther than `near`).
fn edge_pierces(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    boxes: &[(FaceId, Extent3d)],
    near: f64,
) -> Result<bool> {
    let own = crate::topology::edge::faces(b, e, None)?;
    let edge_box = edge_bounding_box(k, b, e, false)?;
    let mut curve = None;
    for &(f, face_box) in boxes {
        if own.contains(&f) || edge_box.are_disjoint(&face_box, near) {
            continue;
        }
        // the edge's curve over its own interval, made once, at the first face it may meet
        if curve.is_none() {
            let Some(c) = crate::topology::edge::create_trimmed_nurbs_curve(k, b, e)? else {
                return Ok(false);
            };
            curve = Some(c);
        }
        let Some(c) = curve.as_ref() else {
            return Ok(false);
        };
        let interval = c.natural_interval();
        let ends = [
            c.evaluate_point(k, interval.min())?,
            c.evaluate_point(k, interval.max())?,
        ];
        let hits =
            match solidcore_kernel::intersect::api_intersectors::intersect_curve_face(k, c, b, f) {
                Ok(h) => h,
                // (a solve that gives up decides nothing about this pair; a stop is passed on)
                Err(err) if matches!(err, crate::error::SolidError::Cancelled { .. }) => {
                    return Err(err)
                }
                Err(_) => continue,
            };
        let away = |p: crate::math::Point3| ends.iter().all(|q| (p - *q).length() > near);
        if hits.points.iter().any(|&p| away(p))
            || hits.curves.iter().any(|o| {
                let i = o.natural_interval();
                [i.min(), i.max()]
                    .iter()
                    .filter_map(|&t| o.evaluate_point(k, t).ok())
                    .any(away)
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}
