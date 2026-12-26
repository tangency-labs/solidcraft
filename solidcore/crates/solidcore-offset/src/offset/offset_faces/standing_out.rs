//! (not in the fork, solidcraft#39584) A flat face moved past the end of a wall that goes on
//! further along, with something standing out of the body between the wall's two stretches.
//!
//! A face beside the moved one that closes to nothing on the way is squeezed out, and the move
//! goes on along the face across it (`first_closing`). That is right for a chamfer: the moved face
//! runs on over what the chamfer led to. It is wrong for a wall that a rod in the body's side cuts
//! in two from end to end: the wall's upper stretch closes where the rod begins, but the wall is
//! one plane and goes on below the rod. The moved face ends on that plane, whatever stands out of
//! it, as it does where the rod stops short of the wall's ends and the wall is one face round it.
//! Going on along the rod's face instead cut the rod off at the moved face's new height. The same
//! the other way round: a pocket's floor raised past a groove in the pocket's wall filled the
//! groove up to the floor's new height.
//!
//! So where the walls beside the moved face all run along its normal, the move is what its
//! outline sweeps: the prism on it, taken from the body (moved in) or added to it (moved out). With
//! `B` the body and `W` that prism the result is `B - W` or `B + W`, and nothing outside the outline
//! changes. Which way the faces move is decided from the body before anything is built. What the
//! prism is not made for (a wall that leans, one that ends for good, as a blind hole's at its floor,
//! a face moved past the whole of what stands out, so that it would be left loose) goes on as one
//! local operation, which refuses a face turned inside out.

use super::pockets::is_wall;
use super::{
    closes_at, face_across, face_edges, height, holes, Closing, OffsetFacesExecutive,
    TANGENCY_TOL_DEG,
};
use crate::blend::fillet_overflow::edge_curve;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::{det, EFF_ZERO_SQRT};
use crate::offset::offset_executive::consumed;
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::query::api_queries::{edge_closest_point, edge_inward, face_get_boundary_loops};
use crate::topology::brep::local_operation::apply_tools;
use crate::topology::brep::p5::remove_topological_edges_and_vertices;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

/// Whether a wall beside one of the plane faces `moved` that closes at `step` on the way to
/// `distance` goes on past what stands out there ([`goes_on`]).
///
/// # Errors
///
/// Those of the topology queries and the normals.
pub(super) fn stands_out_at(
    k: &Kernel,
    b: &mut Brep,
    moved: &[FaceId],
    step: f64,
    distance: f64,
    tol: f64,
) -> Result<bool> {
    for &f in moved {
        let Some(p) = consumed::plane(b, f)? else {
            return Ok(false);
        };
        for wall in faces_beside(b, f, moved)? {
            let Some(closing) = closes_at(b, wall, p, moved)? else {
                continue;
            };
            let here = (closing.height - step).abs() <= tol.max(closing.tolerance);
            if here && !closing.meets_staying && goes_on(k, b, wall, p, &closing, distance, tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The faces across the edges of `f`, each once, `moved` ones left out.
fn faces_beside(b: &Brep, f: FaceId, moved: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut beside = Vec::new();
    for e in face_edges(b, f)? {
        for g in edge::faces(b, e, None)? {
            if !moved.contains(&g) && !beside.contains(&g) {
                beside.push(g);
            }
        }
    }
    Ok(beside)
}

/// Whether the plane face `wall`, beside a moved face on `p` and closing at `closing`, is only the
/// first stretch of a wall that goes on: the face across its far edge leaves its plane to the
/// side the move does not reach (out of the body for a face moved in, into it for one moved out), and
/// another face lies on the same plane, facing the same way, past a part of the far edge along `p`'s
/// normal, beginning further away than `distance` goes. (A part: a notch up to what stands out
/// leaves the wall in two there, neither past the whole edge.)
fn goes_on(
    k: &Kernel,
    b: &mut Brep,
    wall: FaceId,
    p: consumed::Plane,
    closing: &Closing,
    distance: f64,
    tol: f64,
) -> Result<bool> {
    let Some(plane) = consumed::plane(b, wall)? else {
        return Ok(false);
    };
    let aside = plane.normal * -distance.signum();
    let Ok(along) = p.normal.cross(plane.normal).unitize() else {
        return Ok(false);
    };
    for e in face_edges(b, wall)? {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let ((from, from_slack), (to, to_slack)) = (height(b, p, s)?, height(b, p, t)?);
        if from.abs() <= from_slack || to.abs() <= to_slack {
            continue;
        }
        let Some(across) = face_across(b, e, wall)? else {
            continue;
        };
        // (the wall's edges are lines, so this is a point of the edge)
        let (first, last) = (vertex::point(b, s)?, vertex::point(b, t)?);
        let middle = (first + last) * 0.5;
        let (x, y) = (first.dot(along), last.dot(along));
        if leaves_to(k, b, e, across, (middle, aside), tol)?
            && next_stretch(
                b,
                wall,
                plane,
                p,
                closing.height,
                [x.min(y), x.max(y)],
                along,
                tol,
            )?
            .is_some_and(|next| distance.abs() + tol < next)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether face `f` leaves its edge `e` to the side `aside` of a plane through the edge. A face
/// tangent to the plane there (a round at the foot of what stands out) is told by its cylinder's
/// axis; one on another surface is not shown to.
fn leaves_to(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: FaceId,
    (at, aside): (Vec3, Vec3),
    tol: f64,
) -> Result<bool> {
    let rise = edge_inward(k, b, e, f)?.unitize()?.dot(aside);
    if rise.abs() > det::sin(TANGENCY_TOL_DEG.to_radians()) {
        return Ok(rise > 0.0);
    }
    Ok(holes::cylinder_of(k, b, f, tol)?.is_some_and(|c| c.off_axis_vector(at).dot(aside) < 0.0))
}

/// How far from `p` the next face on `plane` past the height `from` begins, among those that face the
/// way `plane` does and share a length with `[start, end]` along the unit direction `along`; `None`
/// where there is none.
fn next_stretch(
    b: &Brep,
    wall: FaceId,
    plane: consumed::Plane,
    p: consumed::Plane,
    from: f64,
    [start, end]: [f64; 2],
    along: Vec3,
    tol: f64,
) -> Result<Option<f64>> {
    let mut next: Option<f64> = None;
    for g in crate::topology::brep::p1::faces(b, None)? {
        if g == wall {
            continue;
        }
        let Some(q) = consumed::plane(b, g)? else {
            continue;
        };
        if q.normal.dot(plane.normal) <= 0.0
            || q.normal.cross(plane.normal).length() > EFF_ZERO_SQRT
        {
            continue;
        }
        let mut begins = f64::INFINITY;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut past = true;
        for v in crate::topology::face::p4::vertices(b, g, None, false, None)? {
            let x = vertex::point(b, v)?;
            let off = (x - plane.origin).dot(plane.normal).abs();
            let (h, slack) = height(b, p, v)?;
            past &= off <= tol.max(vertex::tolerance(b, v)?)
                && h * from > 0.0
                && h.abs() > from.abs() + slack;
            begins = begins.min(h.abs());
            low = low.min(x.dot(along));
            high = high.max(x.dot(along));
        }
        if past && low.max(start) + tol < high.min(end) && next.is_none_or(|n| begins < n) {
            next = Some(begins);
        }
    }
    Ok(next)
}

/// How far the hull of edge `e` goes from `p` the way of `distance`: its least and greatest height there,
/// each with the errors of its points and the edge's tolerance taken off and added. `None` where no hull of
/// its curve is certain.
fn hull_heights(
    b: &Brep,
    e: EdgeId,
    p: consumed::Plane,
    distance: f64,
) -> Result<Option<[f64; 2]>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let Some(hull) = curve.piece_hull_points(&edge::interval(b, e)?) else {
        return Ok(None);
    };
    let ahead = p.normal * distance.signum();
    let slack = edge::tolerance(b, e)?;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for (x, error) in hull {
        let h = (x - p.origin).dot(ahead);
        low = low.min(h - 2.0 * error - slack);
        high = high.max(h + 2.0 * error + slack);
    }
    Ok((low <= high).then_some([low, high]))
}

/// Whether the spans `of` cover `[start, end]`, gaps up to `tol` left aside.
fn cover(mut of: Vec<[f64; 2]>, [start, end]: [f64; 2], tol: f64) -> bool {
    of.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut reached = start;
    for [from, to] in of {
        if from > reached + tol {
            break;
        }
        reached = reached.max(to);
    }
    reached >= end - tol
}

/// Whether `wall`, a wall along the normal of the moved face on `p` beside its edges `rim`, is there past the
/// height the move goes to, whichever of `rim` it is looked along: where it is not, it ends on the way (the
/// wall of a blind hole at the hole's floor, a boss's at its top), and the prism on the moved face's
/// outline would leave the outline standing there. Something that stands out of the wall, or a hole in it,
/// may lie between. A wall on the other side of `p` (a boss's on a top moved in) runs on as far as
/// the move goes. `false` too where it is not certain.
///
/// - A plane wall is there where an edge of it that lies all past that height does, along the moved face.
/// - A cylinder is where a whole circle of it lies past that height, or every edge of it but its rulings.
///
/// # Errors
///
/// Those of the topology queries and of the curves' reads.
fn reaches_past(
    k: &Kernel,
    b: &mut Brep,
    (wall, rim): (FaceId, &[EdgeId]),
    p: consumed::Plane,
    distance: f64,
    tol: f64,
) -> Result<bool> {
    let ahead = p.normal * distance.signum();
    let mut asked = Vec::new();
    for &e in rim {
        if edge_inward(k, b, e, wall)?.dot(ahead) > 0.0 {
            asked.push(e);
        }
    }
    if asked.is_empty() {
        return Ok(true);
    }
    // the wall's other edges that lie past the height, and whether one may lie nearer
    let mut past = Vec::new();
    let mut nearer = false;
    for e in face_edges(b, wall)? {
        if rim.contains(&e) {
            continue;
        }
        let Some([low, high]) = hull_heights(b, e, p, distance)? else {
            return Ok(false);
        };
        if low > distance.abs() + tol {
            past.push(e);
        } else if high > tol {
            let ruling = match edge::curve(b, e)? {
                Some(curve) => curve.is_linear(k, tol, false)?.linear,
                None => false,
            };
            nearer |= !ruling;
        }
    }
    let Some(plane) = consumed::plane(b, wall)? else {
        if !nearer {
            return Ok(true);
        }
        let Some(cylinder) = holes::cylinder_of(k, b, wall, tol)? else {
            return Ok(false);
        };
        for e in past {
            let (s, t) = edge::start_end_vertices(b, e)?;
            let Some(curve) = edge::curve(b, e)?.filter(|_| s == t) else {
                continue;
            };
            // (a circle as wide as the cylinder goes round it)
            let round = curve.is_arc(k, 32, tol)?;
            if round.is_some_and(|(_, radius, ..)| (radius - cylinder.radius()).abs() <= tol) {
                return Ok(true);
            }
        }
        return Ok(false);
    };
    let Ok(along) = p.normal.cross(plane.normal).unitize() else {
        return Ok(false);
    };
    let span = |b: &Brep, e: EdgeId| -> Result<Option<[f64; 2]>> {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let (x, y) = (
            vertex::point(b, s)?.dot(along),
            vertex::point(b, t)?.dot(along),
        );
        Ok(Some([x.min(y), x.max(y)]))
    };
    let mut spans = Vec::new();
    for e in past {
        spans.extend(span(b, e)?);
    }
    for e in asked {
        // (the moved face and the wall are planes, so this edge is a line)
        if !span(b, e)?.is_some_and(|along_f| cover(spans.clone(), along_f, tol)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the plane face `f` goes round the corner where its edges `e` and `g`, lines, meet: it takes more
/// than half a turn there, as at the inner corners of a notch. `false` where they do not meet.
fn goes_round(k: &Kernel, b: &mut Brep, f: FaceId, [e, g]: [EdgeId; 2]) -> Result<bool> {
    let ((Some(s), Some(t)), (Some(from), Some(to))) = (
        edge::start_end_vertices(b, e)?,
        edge::start_end_vertices(b, g)?,
    ) else {
        return Ok(false);
    };
    let (corner, other) = if from == s || from == t {
        (from, to)
    } else if to == s || to == t {
        (to, from)
    } else {
        return Ok(false);
    };
    let Ok(leaving) = (vertex::point(b, other)? - vertex::point(b, corner)?).unitize() else {
        return Ok(false);
    };
    let into = edge_inward(k, b, e, f)?.unitize()?;
    Ok(leaving.dot(into) < -det::sin(TANGENCY_TOL_DEG.to_radians()))
}

/// The numbers of `b`'s material and empty regions.
fn regions(b: &Brep) -> Result<(usize, usize)> {
    let (mut solid, mut empty) = (0_usize, 0_usize);
    for r in crate::topology::brep::p1::regions(b, None)? {
        if b.region(r)?.is_void() == 0 {
            solid += 1;
        } else {
            empty += 1;
        }
    }
    Ok((solid, empty))
}

/// The middle of edge `e` of `b`, `None` for an edge without a curve.
fn middle_of(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    Ok(Some(curve.evaluate_point(k, edge::interval(b, e)?.mid())?))
}

/// Whether edge `e` of `tool`, whose middle is `middle`, is the copy of an edge with its middle at
/// `at`. A closed edge can start elsewhere on its curve, so it is told by its distance.
fn is_copy_at(
    k: &Kernel,
    tool: &Brep,
    (e, middle): (EdgeId, Vec3),
    at: Vec3,
    tol: f64,
) -> Result<bool> {
    if (middle - at).length() <= tol {
        return Ok(true);
    }
    let (s, t) = edge::start_end_vertices(tool, e)?;
    Ok(s == t && edge_closest_point(k, tool, e, at)?.closest.distance <= tol)
}

/// The prism on the plane face `f` of `b` (on `p`) over `distance` along its normal, its end
/// carrying what `f` carries, its sides what the walls beside `f` do and its end's edges what
/// `f`'s edges do, so the faces it leaves on the body stand for those.
///
/// It is made at the tolerance of `b`, or of `f`'s outline where that is wider, where that is finer
/// than the kernel's own: a Boolean's result takes the wider tolerance of its two operands.
fn prism(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    p: consumed::Plane,
    distance: f64,
    tol: f64,
) -> Result<Brep> {
    let rim = face_edges(b, f)?;
    let mut curves = Vec::new();
    let mut zone = b.tolerance();
    for &e in &rim {
        curves.push(edge_curve(k, b, e)?);
        zone = zone.max(edge::tolerance(b, e)?);
        let (s, t) = edge::start_end_vertices(b, e)?;
        for v in [s, t].into_iter().flatten() {
            zone = zone.max(vertex::tolerance(b, v)?);
        }
    }
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let direction = p.normal * distance.signum();
    let own = k.tolerances.zone_tol_3d;
    k.tolerances.zone_tol_3d = own.min(zone);
    let made =
        crate::sweep::api_brep::create_linear_sweep(k, &refs, direction, distance.abs(), true);
    k.tolerances.zone_tol_3d = own;
    let mut tool = made?;

    let mut pairs = Vec::new();
    // the two ends, by their height over `p`
    let mut start = Vec::new();
    for &t in tool.face_list() {
        let Some(q) = consumed::plane(&tool, t)? else {
            continue;
        };
        if q.normal.dot(p.normal).abs() < 0.5 {
            continue;
        }
        let level = (q.origin - p.origin).dot(p.normal);
        if (level - distance).abs() < level.abs() {
            pairs.push((EntityRef::Face(f), EntityRef::Face(t)));
        } else {
            start.push(t);
        }
    }
    let mut copies = Vec::new();
    for &t in tool.edge_list() {
        if let Some(middle) = middle_of(k, &tool, t)? {
            copies.push((t, middle));
        }
    }
    let moved = p.normal * distance;
    for e in rim {
        let (Some(wall), Some(at)) = (face_across(b, e, f)?, middle_of(k, b, e)?) else {
            continue;
        };
        for &copy in &copies {
            if is_copy_at(k, &tool, copy, at, tol)? {
                for side in edge::faces(&tool, copy.0, None)? {
                    let pair = (EntityRef::Face(wall), EntityRef::Face(side));
                    if !start.contains(&side) && !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
            } else if is_copy_at(k, &tool, copy, at + moved, tol)? {
                pairs.push((EntityRef::Edge(e), EntityRef::Edge(copy.0)));
            }
        }
    }
    copy_local_sweep_attributes(k, b, &pairs, &mut tool)?;
    Ok(tool)
}

/// Takes out the edges of `b` in one of `planes`, where the moved faces were, between two pieces of one
/// surface: a wall that ended on the moved face and now runs on past it.
fn join_at(k: &mut Kernel, b: &mut Brep, planes: &[consumed::Plane]) -> Result<()> {
    let mut keep = Vec::new();
    let mut ends = Vec::new();
    let all = crate::topology::brep::p1::edges(b, None)?;
    let count = all.len();
    for e in all {
        let (s, t) = edge::start_end_vertices(b, e)?;
        let mut there = false;
        for &p in planes {
            let mut on = s.is_some() && t.is_some();
            for v in [s, t].into_iter().flatten() {
                let (h, slack) = height(b, p, v)?;
                on &= h.abs() <= slack;
            }
            there |= on;
        }
        if there && edge::is_topological(k, b, e, 1.0)?.is_topological {
            ends.extend([s, t].into_iter().flatten());
        } else {
            keep.push(e);
        }
    }
    if keep.len() == count {
        return Ok(());
    }
    let mut kept_vertices = crate::topology::brep::p1::vertices(b, None)?;
    kept_vertices.retain(|v| !ends.contains(v));
    remove_topological_edges_and_vertices(k, b, Some(&keep), Some(&kept_vertices))
}

impl OffsetFacesExecutive {
    /// The plane faces `moved` moved by `distance` as the prisms their outlines sweep
    /// ([module](self)). `false`, `b` as it was, where that is not the move: a moved face beside
    /// another, or beside a face that does not run along its normal, a wall that ends on the way
    /// ([`reaches_past`]) and does not go on ([`goes_on`]), a hole or a boss of whose walls none reaches
    /// past by itself, a notch two of whose neighbouring walls do not, or a piece of the body, or of the
    /// space in it, cut loose.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, of building the prisms and of the Booleans.
    pub(super) fn move_as_prisms(
        k: &mut Kernel,
        b: &mut Brep,
        moved: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<bool> {
        let mut planes = Vec::new();
        for &f in moved {
            let Some(p) = consumed::plane(b, f)? else {
                return Ok(false);
            };
            for e in face_edges(b, f)? {
                let Some(wall) = face_across(b, e, f)? else {
                    return Ok(false);
                };
                if moved.contains(&wall) || !is_wall(k, b, wall, p.normal, distance.abs(), tol)? {
                    return Ok(false);
                }
            }
            let rims = face_edges(b, f)?;
            let mut interrupted = Vec::new();
            for wall in faces_beside(b, f, moved)? {
                let Some(closing) = closes_at(b, wall, p, moved)? else {
                    let mut rim = Vec::new();
                    for &e in &rims {
                        if face_across(b, e, f)? == Some(wall) {
                            rim.push(e);
                        }
                    }
                    if !reaches_past(k, b, (wall, &rim), p, distance, tol)? {
                        return Ok(false);
                    }
                    continue;
                };
                let on_the_way = closing.height * distance > 0.0
                    && closing.height.abs() < distance.abs() + tol.max(closing.tolerance);
                if on_the_way
                    && (closing.meets_staying || !goes_on(k, b, wall, p, &closing, distance, tol)?)
                {
                    return Ok(false);
                }
                if on_the_way {
                    interrupted.push(wall);
                }
            }
            // A hole in the moved face, or a boss on it, whose every wall ends on the way is gone past
            // there, though another one lies in line with it further on.
            let loops = face_get_boundary_loops(b, f)?;
            let mut uses = loops.edges.into_iter();
            for (at, &count) in loops.edge_counts.iter().enumerate() {
                let rim: Vec<EdgeId> = uses.by_ref().take(count).collect();
                let mut ends = Vec::new();
                for &e in &rim {
                    let wall = face_across(b, e, f)?;
                    ends.push(wall.is_some_and(|wall| interrupted.contains(&wall)));
                }
                // (the first loop is the face's outer one)
                if at > 0 && !ends.is_empty() && ends.iter().all(|&x| x) {
                    return Ok(false);
                }
                // So is a notch in its outline, where two such walls meet at a corner the face goes round.
                // Those of a belt round the body, or of a groove round a slot, meet at corners in it.
                let next = rim.iter().zip(&ends).cycle().skip(1);
                for ((&e, &here), (&g, &there)) in rim.iter().zip(&ends).zip(next) {
                    if here && there && goes_round(k, b, f, [e, g])? {
                        return Ok(false);
                    }
                }
            }
            planes.push(p);
        }
        let mut tools = Vec::new();
        for (&f, &p) in moved.iter().zip(&planes) {
            tools.push((prism(k, b, f, p, distance, tol)?, distance > 0.0));
        }
        let (solid, empty) = regions(b)?;
        b.with_rollback(
            |b| {
                apply_tools(k, b, tools)?;
                let (solid_now, empty_now) = regions(b)?;
                if solid_now > solid || empty_now > empty {
                    return Ok(false);
                }
                join_at(k, b, &planes)?;
                b.refresh_cached_topology();
                Ok(true)
            },
            |r| matches!(r, Ok(true)),
        )
    }
}
