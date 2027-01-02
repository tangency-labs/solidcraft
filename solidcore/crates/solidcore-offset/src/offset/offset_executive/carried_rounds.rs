//! A round along a straight edge and its part carried on over a curved face, as one face
//! (tangency-labs/solidcraft#45988).
//!
//! Not upstream. A round on a straight edge that runs on over a curved face is two faces: a
//! cylinder, and the surface the ball sweeps once it rolls on the curved face too. They meet in
//! the ball's circle where it first touches that face. In an inward shell a corner beside the
//! cylinder moves towards that circle, and past it the corner's edges run on the other face.
//! Those edges would be between faces that do not meet in the body, so they are not made.
//!
//! Both faces are one surface: the second one's net run back straight along the cylinder, which
//! goes on in the same direction at the circle. On the private copy the cavity is made from, the
//! two become one face on it, so a corner can pass the circle. The body the cavity is taken from
//! keeps both faces.
//!
//! Bounds: no recursion; each edge is tried once.

use super::cancel::privately;
use crate::boolean::topology_intersector::curved_strip::net_cut;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{CPoint, NOW};
use crate::surface::implicit::{off_surface_bound, AnalyticSupport};
use crate::surface::procedural_blend::BlendRef;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p10::subdivide_face_at_knots;
use crate::topology::brep::{p1 as bp1, p2 as bp2, p3 as bp3, p4, p5};
use crate::topology::trimming_tools::check_face;
use crate::topology::{edge, face::p2 as fp2, face::p4 as fp4, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::carried_rounds";

/// How many times its needed length the net is run back, so that the cylinder's far end lies
/// inside the surface.
const RUN_BACK: f64 = 1.5;

/// How far the control points may slide along the arc where they take over their speed, as a
/// part of the arc's size.
const SLIDE: f64 = 1e-3;

/// The part of the tolerance that a slide may take the control points off the cylinder by, at
/// most, for an arc whose size is its radius or more.
const OFF_CYLINDER: f64 = 0.1;

/// An edge whose faces turn by less than this many degrees is a smooth one.
const SMOOTH_DEG: f64 = 1.0;

/// Whether a round of `b` beside no face of `open` has a part carried on over a curved face, past
/// which a corner beside it can move: only then does [`Kernel::with_carried_rounds_joined`] make a
/// shell otherwise.
///
/// # Errors
///
/// Those of the topology queries; a cancellation.
pub fn has_carried_rounds(k: &mut Kernel, b: &Brep, open: &[FaceId]) -> Result<bool> {
    let mut b = b.clone_standing_for_self_keeping_definitions()?;
    for f in carried_on(&mut b, open)? {
        if !cylinders_beside(k, &mut b, f, open)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Makes each round of `source` and its carried-on part one face, faces of `open` left alone.
/// Whether any became one. `source` keeps the faces that do not. No application sees the edits:
/// `source` is a private copy, and a trial may be dropped.
///
/// # Errors
///
/// Those of the topology queries and of the copies; a cancellation.
pub(super) fn join(k: &mut Kernel, source: &mut Brep, open: &[FaceId]) -> Result<bool> {
    privately(k, |k| join_each(k, source, open))
}

/// [`join`], with the edits seen.
fn join_each(k: &mut Kernel, source: &mut Brep, open: &[FaceId]) -> Result<bool> {
    part_between_ends(k, source, open)?;
    let mut joined = false;
    for f in carried_on(source, open)? {
        for (round, e) in cylinders_beside(k, source, f, open)? {
            let Some(surface) = run_back(k, source, round, f, e)? else {
                continue;
            };
            let mut trial = source.clone_standing_for_self_keeping_definitions()?;
            let one = one_face(k, &mut trial, [round, f], e, &surface);
            if crate::error::ignored(one)?.unwrap_or(false) {
                *source = trial;
                joined = true;
                break;
            }
        }
    }
    Ok(joined)
}

/// Parts each cylinder of `b` that is carried on at both its ends along a circle halfway between
/// them, so that each end has a cylinder of its own to become one face with. One that cannot be
/// parted stays whole, and is joined at one end.
///
/// # Errors
///
/// Those of the topology queries and of the copies; a cancellation.
#[allow(
    clippy::float_arithmetic,
    reason = "the height of the circle a cylinder is parted along"
)]
fn part_between_ends(k: &mut Kernel, b: &mut Brep, open: &[FaceId]) -> Result<()> {
    let mut ends: Vec<(FaceId, EdgeId)> = Vec::new();
    for f in carried_on(b, open)? {
        ends.extend(cylinders_beside(k, b, f, open)?);
    }
    for (i, &(round, first)) in ends.iter().enumerate() {
        let Some(&(_, second)) = ends.iter().skip(i + 1).find(|(r, _)| *r == round) else {
            continue;
        };
        let (Some(a), Some(c)) = (
            edge::start_end_vertices(b, first)?.0,
            edge::start_end_vertices(b, second)?.0,
        ) else {
            continue;
        };
        let (a, c) = (b.vertex(a)?.point, b.vertex(c)?.point);
        let Some(cylinder) = b.face(round)?.surface.as_ref() else {
            continue;
        };
        // v runs evenly along the cylinder
        let domain = cylinder.natural_uv_domain_with_nurb(k)?;
        let u = 0.5 * (domain.min().x + domain.max().x);
        let (low, high) = (domain.min().y, domain.max().y);
        let bottom = cylinder.evaluate_point(k, Point2::new(u, low))?;
        let up = cylinder.evaluate_point(k, Point2::new(u, high))? - bottom;
        let middle = Vec3::new(
            0.5 * (a.x + c.x) - bottom.x,
            0.5 * (a.y + c.y) - bottom.y,
            0.5 * (a.z + c.z) - bottom.z,
        );
        let v = low + (high - low) * middle.dot(up) / up.dot(up);
        let mut trial = b.clone_standing_for_self_keeping_definitions()?;
        let parted = bp3::edit_brep(k, &mut trial, |k, b, scope| {
            let key_of = scope.env.key_of;
            let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
                key: key_of(EntityRef::Edge(e)).key,
                type_code: kind,
            };
            subdivide_face_at_knots(k, b, scope.env, &curve_ref, round, &[], &[v])
        });
        if crate::error::ignored(parted)?.is_some() {
            *b = trial;
        }
    }
    Ok(())
}

/// The rounds of `b` not in `open` that are no cylinder: those a ball swept along a curved face.
/// Only exact ones, whose net is the round itself: the joined face has no definition but its net,
/// and its offset is taken from that. A net that only comes near its round is left alone.
fn carried_on(b: &mut Brep, open: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut carried = Vec::new();
    for f in bp1::faces(b, None)? {
        let round = b.face(f)?.surface.as_ref().is_some_and(|s| {
            matches!(s.procedural_blend(), Some(BlendRef::Exact { .. }))
                && !matches!(s.kind(), SurfaceKind::Cone(_))
        });
        if round && !open.contains(&f) {
            carried.push(f);
        }
    }
    Ok(carried)
}

/// The cylinders not in `open` that the round `f` is carried on from, each with the edge between
/// them, where a corner can pass that edge ([`sharp_edge_crosses`]).
fn cylinders_beside(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
) -> Result<Vec<(FaceId, EdgeId)>> {
    let mut beside = Vec::new();
    for e in fp4::edges(&*b, f, None, false, None)? {
        k.check_cancelled(OP)?;
        let round = match *edge::faces(b, e, None)?.as_slice() {
            [a, c] if a == f && c != f => c,
            [a, c] if c == f && a != f => a,
            _ => continue,
        };
        let cylinder = matches!(
            b.face(round)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Cone(c)) if c.is_cylinder()
        );
        if cylinder && !open.contains(&round) && sharp_edge_crosses(k, b, round, f, e)? {
            beside.push((round, e));
        }
    }
    Ok(beside)
}

/// Whether a face meets both `round` and `f` in an edge that is no smooth one: a corner can pass
/// the edge `e` between the two only along such an edge. Beside a face both run smoothly into,
/// the corner lies past `e` already, or never reaches it.
fn sharp_edge_crosses(
    k: &Kernel,
    b: &mut Brep,
    round: FaceId,
    f: FaceId,
    e: EdgeId,
) -> Result<bool> {
    let mut beside = [Vec::new(), Vec::new()];
    for (own, found) in [round, f].into_iter().zip(&mut beside) {
        for other in fp4::edges(&*b, own, None, false, None)? {
            if other == e || edge::is_tangent_edge(k, b, other, SMOOTH_DEG, false)? {
                continue;
            }
            found.extend(
                edge::faces(b, other, None)?
                    .into_iter()
                    .filter(|&g| g != own),
            );
        }
    }
    let [near, far] = beside;
    Ok(near.iter().any(|g| far.contains(g)))
}

/// Gives both `faces` of `b` the surface `on` and takes the edge `e` between them out. Whether
/// they are one face then.
fn one_face(
    k: &mut Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    e: EdgeId,
    on: &Surface,
) -> Result<bool> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    let [_, carried] = faces;
    b.clear_attributes(EntityRef::Face(carried))?;
    bp3::edit_brep(k, b, |k, b, scope| {
        for f in faces {
            let face_ref = (scope.env.key_of)(EntityRef::Face(f));
            bp2::replace_surface(
                k,
                b,
                scope.env,
                f,
                on.clone(),
                face_ref,
                bp2::OldSurface::Delete,
                true,
            )?;
        }
        let mut delete = p4::DeleteEnv::from_notify(scope.env);
        p4::delete_edge(k, b, &mut delete, e, faces.first().copied())
    })?;
    let left: Vec<FaceId> = faces
        .iter()
        .copied()
        .filter(|&f| b.face(f).is_ok())
        .collect();
    let &[one] = left.as_slice() else {
        return Ok(false);
    };
    fp2::set_uv_domain(b, one, &on.natural_uv_domain_with_nurb(k)?)?;
    // the edges that ran along both faces are one edge again: tangent where the faces met, their
    // curvature different there, as the ball starts to roll on the curved face. Left in two, the
    // offset found no neighbour to end either at, and put the corner between them anywhere. Each end
    // on its own: one whose join would grow a tolerance does not undo the other's
    for v in [start, end].into_iter().flatten() {
        p5::remove_topological_joins_between_tangent_curves(k, b, &[v])?;
    }
    b.refresh_cached_topology();
    let tolerance = b.face(one)?.tolerance;
    check_face(k, b, one, tolerance, None, false)?;
    Ok(true)
}

/// The net of `f`'s surface, its control points by rows along u.
fn net_of<'a>(k: &Kernel, b: &'a Brep, f: FaceId) -> Result<Option<&'a BSplineSurface>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    Ok(match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(net) => Some(net),
        SurfaceKind::Torus(t) => Some(t.base().base()),
        SurfaceKind::SurfOfRevolution(r) => Some(r.base()),
        _ => None,
    })
}

/// The point a homogeneous control point stands for, and its weight.
fn plain(c: &CPoint) -> (Point3, f64) {
    let w = if c.w == NOW { 1.0 } else { c.w };
    (Point3::new(c.x / w, c.y / w, c.z / w), w)
}

/// The surface of the carried-on part `f` run back straight past its end at the edge `e`, over
/// all of the cylinder `round`; `None` where `f`'s net does not end in that edge or does not
/// leave it along the cylinder, or where the piece added is not proved to lie on the cylinder
/// within the body's tolerance ([`on_cylinder`]).
fn run_back(k: &Kernel, b: &Brep, round: FaceId, f: FaceId, e: EdgeId) -> Result<Option<Surface>> {
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let ends = [b.vertex(s)?.point, b.vertex(t)?.point];
    let tol = b.tolerance();
    let Some(net) = net_of(k, b, f)?.and_then(BSplineSurface::gw_nurb) else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    let rows = net.cpts();
    let far: Vec<Point3> = fp4::vertices(b, round, None, false, None)?
        .into_iter()
        .map(|v| b.vertex(v).map(|v| v.point))
        .collect::<Result<_>>()?;
    for along_u in [true, false] {
        for back in [false, true] {
            // columns of the net that run away from the edge, each from its first point on
            let columns: Vec<Vec<CPoint>> = if along_u {
                (0..=net.m())
                    .map(|j| rows.iter().filter_map(|r| r.get(j).copied()).collect())
                    .collect()
            } else {
                rows.clone()
            };
            let turned = |mut c: Vec<CPoint>| {
                if back {
                    c.reverse();
                }
                c
            };
            let columns: Vec<Vec<CPoint>> = columns.into_iter().map(turned).collect();
            let (degree, knots) = if along_u {
                (p, net.u_knots())
            } else {
                (q, net.v_knots())
            };
            let knots: Vec<f64> = if back {
                knots.iter().rev().map(|u| -u).collect()
            } else {
                knots.to_vec()
            };
            let arc = knots.first().copied();
            let Some((columns, knots)) = run_columns(&columns, &knots, degree, ends, &far, tol)
            else {
                continue;
            };
            let columns: Vec<Vec<CPoint>> = columns.into_iter().map(turned).collect();
            let knots: Vec<f64> = if back {
                knots.iter().rev().map(|u| -u).collect()
            } else {
                knots
            };
            let last = |n: usize| n.saturating_sub(1);
            let long = columns.first().map_or(0, Vec::len);
            let spline = if along_u {
                let pw: Vec<Vec<CPoint>> = (0..long)
                    .map(|i| columns.iter().filter_map(|c| c.get(i).copied()).collect())
                    .collect();
                let (r, s) = (last(knots.len()), last(net.v_knots().len()));
                BSplineSurface::from_data(
                    last(long),
                    net.m(),
                    p,
                    q,
                    r,
                    s,
                    &pw,
                    &knots,
                    net.v_knots(),
                )?
            } else {
                let (r, s) = (last(net.u_knots().len()), last(knots.len()));
                BSplineSurface::from_data(
                    net.n(),
                    last(long),
                    p,
                    q,
                    r,
                    s,
                    &columns,
                    net.u_knots(),
                    &knots,
                )?
            };
            let Some(arc) = arc.map(|u| if back { -u } else { u }) else {
                return Ok(None);
            };
            // the piece added: from the net's far end to the arc
            let all = spline.natural_uv_domain();
            let (mut low, mut high) = (all.min(), all.max());
            let end = if back { &mut low } else { &mut high };
            *(if along_u { &mut end.x } else { &mut end.y }) = arc;
            let added = Extent2d::from_bounds(low.x, low.y, high.x, high.y);
            let proved = on_cylinder(b, round, &spline, &added, tol)?;
            return Ok(proved.then(|| Surface::from(spline)));
        }
    }
    Ok(None)
}

/// Whether the part of `net` over `added` is proved to lie within `tol` of the cylinder `round`'s
/// surface, all over and with the rounding of the net's points and weights ([`off_surface_bound`]).
fn on_cylinder(
    b: &Brep,
    round: FaceId,
    net: &BSplineSurface,
    added: &Extent2d,
    tol: f64,
) -> Result<bool> {
    let cylinder = b
        .face(round)?
        .surface
        .as_ref()
        .and_then(AnalyticSupport::of);
    let (Some(cylinder), Some(piece)) = (cylinder, net_cut(net, added)) else {
        return Ok(false);
    };
    let piece = BSplineSurface::from_nurb(piece, true);
    let bound = off_surface_bound(&piece, &cylinder.implicit(), net)?;
    Ok(bound.is_some_and(|off| off <= tol))
}

/// The net's `columns` over the clamped `knots`, run back straight from their first points, square
/// to the arc those points are the net of. The piece added is a cylinder over that arc, and the
/// columns keep their own course after it. `None` where the arc does not pass the edge's `ends`,
/// or the columns do not leave it that way.
#[allow(
    clippy::float_arithmetic,
    reason = "the control points of the piece that is added"
)]
fn run_columns(
    columns: &[Vec<CPoint>],
    knots: &[f64],
    degree: usize,
    ends: [Point3; 2],
    far: &[Point3],
    tol: f64,
) -> Option<(Vec<Vec<CPoint>>, Vec<f64>)> {
    let first = *knots.first()?;
    let next = *knots.get(degree + 1)?;
    if degree == 0 || !knots.get(..=degree)?.iter().all(|&u| u == first) || next <= first {
        return None;
    }
    let starts: Vec<(Point3, f64)> = columns
        .iter()
        .map(|c| c.first().map(plain))
        .collect::<Option<_>>()?;
    let (origin, _) = *starts.first()?;
    let (middle, _) = *starts.get(starts.len() / 2)?;
    let (last, _) = *starts.last()?;
    let way = (middle - origin).cross(last - middle).unitize().ok()?;
    let leaves = |c: &Vec<CPoint>| Some((plain(c.get(1)?).0 - plain(c.first()?).0).dot(way));
    let speeds: Vec<f64> = columns.iter().map(leaves).collect::<Option<_>>()?;
    let way = if speeds.iter().all(|&s| s > 0.0) {
        way
    } else if speeds.iter().all(|&s| s < 0.0) {
        way * -1.0
    } else {
        return None;
    };
    let height = |p: Point3| (p - origin).dot(way);
    let level = |p: Point3| height(p).abs() <= tol;
    if !ends.into_iter().all(level) || !starts.iter().all(|&(p, _)| level(p)) {
        return None;
    }
    // every other corner of the cylinder lies behind the arc
    let reach = far.iter().map(|&p| -height(p)).fold(0.0, f64::max);
    if reach <= tol || far.iter().any(|&p| height(p) > tol) {
        return None;
    }
    let length = RUN_BACK * reach;
    // How each column leaves the arc: its point's speed, and its weight's rate of change.
    let scale = degree as f64 / (next - first);
    let leaving: Vec<(Vec3, f64)> = columns
        .iter()
        .map(|c| {
            let ((a, wa), (b, wb)) = (plain(c.first()?), plain(c.get(1)?));
            Some(((b - a) * (scale * wb / wa), scale * (wb / wa - 1.0)))
        })
        .collect::<Option<_>>()?;
    let slowest = leaving
        .iter()
        .map(|(v, _)| v.dot(way))
        .fold(f64::INFINITY, f64::min);
    let (_, rate) = *leaving.first()?;
    // (the added piece's last weight is this part of the arc's: it stays well above zero)
    let light = 1.0 - rate * length / slowest / (degree as f64) < 0.5;
    let revolved = !light
        && leaving.iter().all(|&(v, r)| {
            (v - way * v.dot(way)).length() <= 1e-9 * v.length()
                && (r - rate).abs() <= 1e-9 * (1.0 + rate.abs())
        });
    let rational = columns.iter().flatten().any(|c| c.w != NOW);
    let control = |at: Point3, w: f64| {
        let (g, kept) = if rational { (w, w) } else { (1.0, NOW) };
        CPoint::new(at.x * g, at.y * g, at.z * g, kept)
    };
    let steps = degree as f64;
    // The point and the weight that let a column pass the arc at its own speed, `over` before it.
    let before = |start: Point3, w: f64, (speed, rate): (Vec3, f64), over: f64| {
        let turned = 1.0 - rate * over / steps;
        (start - speed * (over / steps / turned), w * turned)
    };
    if revolved {
        // All columns leave straight back and their weights change alike, so the sections of
        // the piece stay the arc whatever the columns' speeds.
        let span = length / slowest;
        let made = columns
            .iter()
            .zip(&starts)
            .zip(&leaving)
            .map(|((c, &(start, w)), &leaves)| {
                let (speed, _) = leaves;
                let run = (0..degree).map(|i| {
                    if i + 1 == degree {
                        let (at, w) = before(start, w, leaves, span);
                        control(at, w)
                    } else {
                        control(start - speed * (span * (steps - i as f64) / steps), w)
                    }
                });
                run.chain(c.iter().copied()).collect()
            })
            .collect();
        let knots = std::iter::repeat_n(first - span, degree + 1)
            .chain(std::iter::repeat_n(first, degree))
            .chain(knots.iter().skip(degree + 1).copied())
            .collect();
        return Some((made, knots));
    }
    // The control points leave the arc askew, along the surface: a short piece takes them over to
    // one speed straight along the cylinder, and a straight piece goes on from there. In the
    // short piece they slide along the arc by at most `SLIDE` of its size. A slide takes them off
    // the cylinder by its square over twice the radius, which stays a part of the tolerance.
    if degree < 3 {
        return None;
    }
    let size = starts
        .iter()
        .map(|(p, _)| p.distance(origin))
        .fold(0.0, f64::max);
    let slide = leaving
        .iter()
        .map(|&(v, r)| (v - way * v.dot(way)).length() + r.abs() * size)
        .fold(0.0, f64::max);
    let allowed = (SLIDE * size).min((OFF_CYLINDER * tol * size).sqrt());
    let over = (allowed * steps / slide).min(0.25 * length / slowest);
    let speed = way * slowest;
    let span = length / slowest;
    let made = columns
        .iter()
        .zip(&starts)
        .zip(&leaving)
        .map(|((c, &(start, w)), &leaves)| {
            let joint = start - speed * over;
            let far = (0..degree)
                .map(|i| control(joint - speed * (span * (steps - i as f64) / steps), w));
            let (last, last_w) = before(start, w, leaves, over);
            let near = (0..degree).map(|i| {
                if i + 1 == degree {
                    control(last, last_w)
                } else {
                    control(joint + speed * (over * i as f64 / steps), w)
                }
            });
            far.chain(near).chain(c.iter().copied()).collect()
        })
        .collect();
    let knots = std::iter::repeat_n(first - over - span, degree + 1)
        .chain(std::iter::repeat_n(first - over, degree))
        .chain(std::iter::repeat_n(first, degree))
        .chain(knots.iter().skip(degree + 1).copied())
        .collect();
    Some((made, knots))
}
