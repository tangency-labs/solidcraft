//! (not upstream, solidcraft#43318) A corner where a post stands a hair proud of a flat side, put at
//! the touch between the two places where the post crosses that side.
//!
//! A cylinder of radius `r` whose axis lies along a plane, `d < r` from it, crosses the plane in two
//! lines `w = sqrt(r^2 - d^2)` to either side of the nearest line, the touch. Where it stands proud
//! by `r - d` within the body's tolerance, all the plane between the two is within the tolerance of
//! the cylinder, and the part is the one with the post flush. A boolean can still leave the corner
//! with a third plane, such as an open top, at one of the two crossings, or leave both with short
//! edges from the one to the other. On a large part `w` is far more than the tolerance (0.011 for a
//! radius of 60 and 1e-6).
//!
//! An inward offset shrinks the cylinder's radius and so moves its two crossings towards the touch,
//! while the plane's own edges keep theirs. The edges of such a corner end apart in the inset. With
//! a sloping third plane the short edge's two ends can come out at one point, and the shell is
//! refused as an edge vanishes; or it comes out as no manifold solid and is refused as that. How far
//! apart the inset's crossings are hangs on the wall, as the inset's radius is `r` less the wall. A
//! corner at the touch has neither fault: the touch is the one point that stays put in every offset,
//! and the flush post's corner is there.
//!
//! So [`at_touches`] makes a copy of the body with each such corner at its touch. The short edges
//! go, and the edges at the corner are drawn again: they are pieces of the line and the conic in
//! which the third plane cuts the side and the cylinder, so they run on along the curve they were on
//! and no surface moves. A corner is one only by the geometry above: nothing here is a width of its own.
//! It is for a shell refused in one of those two ways, and for no other.
//!
//! The post's own seam can end at such a corner, or between the two crossings. A boolean needs a
//! vertex where it ends, so what lies between the crossings can then be more than one short edge, on
//! any two of the three faces: every one of them goes ([`short_edges`]). The seam is a line of the
//! cylinder, and with one end moved it would be none. So once the corner is at the touch the seam is
//! turned to the far side of the post ([`turn_seam_away`]), which moves no point of the body; where
//! the post has such corners on more than one side, it goes to the middle of the widest gap between
//! them ([`turned_from`]). It is turned after the corner has moved, not before: a turn joins the two
//! edges that are left where the old seam ended, and there has to be the one corner by then, with the ends of three edges or more,
//! and no vertex on its own beside it. The seam stays there: put back, it would meet the post's
//! edge beside the corner and leave a piece of that edge as short as those taken out. A body where
//! any other edge ends at such a corner is left alone.
//!
//! Bounds: no recursion; each vertex is looked at once before a corner moves and once after a seam is
//! turned, each pair of such corners once, and each vertex between two crossings once.

use core::f64::consts::PI;

use super::p2::{cone_equation, plane_equation};
use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::offset::wall_room::post_wall_kept;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::brep_ref;
use crate::topology::brep::p3::{edit_brep, squeeze_edge};
use crate::topology::brep::seam_turn::{angle_about, turn_seam_away, widest_gap};
use crate::topology::face::p4 as face4;
use crate::topology::trimming_tools::check_face;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::dip_corners";

/// A full turn, in degrees.
const TURN: f64 = 360.0;

/// A plane: a point and the unit normal.
type Flat = (Point3, Vec3);

/// A cylinder: a point of its axis, the unit axis, and its radius.
#[derive(Debug, Clone, Copy)]
struct Round {
    origin: Point3,
    axis: Vec3,
    radius: f64,
}

/// A corner of a flat side, a post that dips through it, and a plane across both.
#[derive(Debug, Clone, Copy)]
struct Corner {
    vertex: VertexId,
    /// The side's, the post's, and the third plane's face.
    faces: [FaceId; 3],
    post: Round,
    across: Flat,
    /// Where the post comes nearest to the side, on the side and the third plane.
    touch: Point3,
}

/// A body with its corners at their touches ([`at_touches`]).
#[derive(Debug)]
pub(super) struct AtTouches {
    /// The body, its face ids those of the body it was made of.
    pub(super) body: Brep,
    /// The posts at the corners that were moved.
    posts: Vec<Post>,
}

/// A face of a post at a corner that was moved.
#[derive(Debug)]
struct Post {
    face: FaceId,
    /// The third faces of the post's corners, each with its plane.
    across: Vec<(FaceId, Flat)>,
}

impl Post {
    /// The planes of those of the third faces that are in `open`.
    fn openings(&self, open: &[FaceId]) -> Vec<Flat> {
        let on_open = self.across.iter().filter(|(f, _)| open.contains(f));
        on_open.map(|&(_, plane)| plane).collect()
    }
}

impl AtTouches {
    /// The posts' faces that stand on one of the faces `open`: beside its ring there the hollow
    /// ends at the post's foot, so its wall is not to be asked for as another face's is.
    pub(super) fn standing_on(&self, open: &[FaceId]) -> Vec<FaceId> {
        let on_open = self.posts.iter().filter(|p| !p.openings(open).is_empty());
        on_open.map(|p| p.face).collect()
    }

    /// Whether the shell `made` of the body with the faces `open` open keeps the `wall` of each
    /// of those posts on the post's own side of the open faces ([`post_wall_kept`]).
    ///
    /// # Errors
    ///
    /// Those of measuring it.
    pub(super) fn posts_kept(
        &self,
        k: &mut Kernel,
        made: &Brep,
        open: &[FaceId],
        wall: f64,
    ) -> Result<bool> {
        for post in &self.posts {
            let openings = post.openings(open);
            if !openings.is_empty()
                && !post_wall_kept(k, &self.body, made, post.face, &openings, wall)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// A copy of `source` with each corner beside a post that stands proud of a flat side by no more
/// than the tolerance put at the touch (module docs). `None` where there is no such corner off its
/// touch, or one that can't be moved so.
///
/// # Errors
///
/// Those of listing `source`'s topology, of copying and editing it, of turning a post's seam, and
/// of the trimming check of the faces at the moved corners.
pub(super) fn at_touches(k: &mut Kernel, source: &Brep) -> Result<Option<AtTouches>> {
    let corners = corners_of(k, source)?;
    if corners.is_empty() {
        return Ok(None);
    }
    let mut body = source.clone_standing_for_self_keeping_definitions()?;
    let Some(moves) = moves(k, &body, &corners)? else {
        return Ok(None);
    };
    if moves.is_empty() {
        return Ok(None);
    }
    let mut posts = Vec::new();
    for f in bp1::faces(&body, None)? {
        let Some(round) = body.face(f)?.surface.as_ref().and_then(cylinder) else {
            continue;
        };
        let of_post = |corner: &Corner| same_round(corner.post, round, body.tolerance());
        if moves.iter().any(|(corner, _)| of_post(corner)) {
            // those of a corner that was at its touch already as well
            let across = corners.iter().filter(|&corner| of_post(corner));
            let across = across.map(|corner| (corner.faces[2], corner.across));
            posts.push(Post {
                face: f,
                across: across.collect(),
            });
        }
    }
    // the posts whose seam has to go, each with the point its seam is turned opposite to
    let mut turns: Vec<(FaceId, Point3)> = Vec::new();
    for corner in &corners {
        let post = corner.faces[1];
        if turns.iter().any(|&(f, _)| f == post) || !seam_ends_beside(&body, corner)? {
            continue;
        }
        let of_post = corners.iter().filter(|other| other.faces[1] == post);
        let touches: Vec<Point3> = of_post.map(|other| other.touch).collect();
        let Some(from) = turned_from(corner.post, corner.touch, &touches) else {
            return Ok(None);
        };
        turns.push((post, from));
    }
    for (corner, short) in &moves {
        k.check_cancelled(OP)?;
        if !move_corner(k, &mut body, corner, short)? {
            return Ok(None);
        }
    }
    for &(post, from) in &turns {
        if !turn_seam_away(k, &mut body, post, from)? {
            return Ok(None);
        }
    }
    if !turns.is_empty() {
        // the turn takes the old seam's ends out where they only cut an edge in two
        body.refresh_cached_topology();
        for corner in corners_of(k, &body)? {
            // it is still at such a corner
            if seam_ends_beside(&body, &corner)? {
                return Ok(None);
            }
        }
    }
    for (corner, _) in &moves {
        for f in corner.faces {
            check(k, &mut body, f)?;
        }
    }
    // a post may be turned at a corner that was at its touch already
    for &(post, _) in &turns {
        check(k, &mut body, post)?;
    }
    Ok(Some(AtTouches { body, posts }))
}

/// The corners of `b` beside a post that stands a hair proud of a flat side ([`corner_at`]).
fn corners_of(k: &Kernel, b: &Brep) -> Result<Vec<Corner>> {
    let mut found = Vec::new();
    for v in bp1::vertices(b, None)? {
        k.check_cancelled(OP)?;
        found.extend(corner_at(b, v)?);
    }
    Ok(found)
}

/// Whether a seam of `corner`'s post ends at the corner or elsewhere between the two crossings: an
/// edge with the post's face on both sides, one of its ends as near to the same touch as a corner.
fn seam_ends_beside(b: &Brep, corner: &Corner) -> Result<bool> {
    let post = corner.faces[1];
    for e in face4::edges(b, post, None, false, None)? {
        if edge::faces(b, e, None)?.as_slice() != [post] {
            continue;
        }
        let (from, to) = edge::start_end_vertices(b, e)?;
        for v in [from, to].into_iter().flatten() {
            if v == corner.vertex || beside(b, corner, v)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the vertex `v` of `b` lies at `corner` or elsewhere between the two crossings there.
fn beside(b: &Brep, corner: &Corner, v: VertexId) -> Result<bool> {
    let side = corner.faces[0];
    let Some(flat) = b.face(side)?.surface.as_ref().and_then(plane_equation) else {
        return Ok(false);
    };
    Ok(lies_beside(
        vertex::point(b, v)?,
        flat,
        corner.post,
        corner.across,
        b.tolerance(),
    ))
}

/// Whether `at` lies on both planes `side` and `across` within `tolerance`, between the two places
/// where the cylinder `post` crosses `side` there. The two planes and the cylinder have one touch, so
/// all such points are at one corner. A point of the post's edge between the crossings is off `side`
/// by as much as the post is proud.
fn lies_beside(at: Point3, side: Flat, post: Round, across: Flat, tolerance: f64) -> bool {
    let on = |(origin, normal): Flat| (at - origin).dot(normal).abs() <= tolerance;
    on(side) && on(across) && touch_beside(at, side, post, across, tolerance).is_some()
}

/// The point of the cylinder `post` that a seam is to be turned opposite to, so that it lies in the
/// middle of the widest gap that `touches` leave round the post: `touch` where that is the only one.
/// `None` where a touch is on the axis.
fn turned_from(post: Round, touch: Point3, touches: &[Point3]) -> Option<Point3> {
    let out = touch - post.origin;
    let x = (out - out.dot(post.axis) * post.axis).unitize().ok()?;
    let y = post.axis.cross(x);
    let placement = Axis2Placement::new(post.origin, x, y);
    let mut at = Vec::new();
    for &p in touches {
        at.push((angle_about(&placement, p)?, 0.0));
    }
    let (start, width) = widest_gap(&mut at)?;
    let (s, c) = det::sin_cos(start + 0.5 * width);
    Some(post.origin - post.radius * (c * x + s * y))
}

/// Whether `a` and `b` are one cylinder within `tolerance`.
fn same_round(a: Round, b: Round, tolerance: f64) -> bool {
    a.axis.cross(b.axis).length() <= EFF_ZERO_SQRT
        && (b.origin - a.origin).cross(a.axis).length() <= tolerance
        && (a.radius - b.radius).abs() <= tolerance
}

/// The corner of `b` at `v`, where its three faces are a plane, a cylinder that dips through it by no
/// more than the tolerance beside `v`, and a plane across both, and `v` lies between the two
/// crossings.
fn corner_at(b: &Brep, v: VertexId) -> Result<Option<Corner>> {
    let faces = vertex::faces(b, v)?;
    let &[f, g, h] = faces.as_slice() else {
        return Ok(None);
    };
    let at = vertex::point(b, v)?;
    for [side, post, across] in [
        [f, g, h],
        [f, h, g],
        [g, f, h],
        [g, h, f],
        [h, f, g],
        [h, g, f],
    ] {
        let (Some(flat), Some(round), Some(third)) = (
            b.face(side)?.surface.as_ref().and_then(plane_equation),
            b.face(post)?.surface.as_ref().and_then(cylinder),
            b.face(across)?.surface.as_ref().and_then(plane_equation),
        ) else {
            continue;
        };
        if let Some(touch) = touch_beside(at, flat, round, third, b.tolerance()) {
            return Ok(Some(Corner {
                vertex: v,
                faces: [side, post, across],
                post: round,
                across: third,
                touch,
            }));
        }
    }
    Ok(None)
}

/// The cylinder `surface` is, if it is one.
fn cylinder(surface: &crate::surface::surface::Surface) -> Option<Round> {
    let cone = cone_equation(surface)?;
    (cone.tan_angle == 0.0).then_some(Round {
        origin: cone.origin,
        axis: cone.axis,
        radius: cone.radius,
    })
}

/// The point of the planes `side` and `across` where the cylinder `post` comes nearest to `side`,
/// where it dips through `side` by no more than `tolerance` and `at`, a point of both planes, lies
/// between its two crossings with `side`.
fn touch_beside(
    at: Point3,
    side: Flat,
    post: Round,
    across: Flat,
    tolerance: f64,
) -> Option<Point3> {
    let (origin, normal) = side;
    // the plane has to lie along the axis; what is left of a lean is taken up by the distance
    // being measured beside `at`
    if post.axis.dot(normal).abs() > EFF_ZERO_SQRT {
        return None;
    }
    let along = post.axis.cross(normal).unitize().ok()?;
    let foot = post.origin + (at - post.origin).dot(post.axis) * post.axis;
    let away = (foot - origin).dot(normal).abs();
    let proud = post.radius - away;
    if !(proud > 0.0 && proud <= tolerance) {
        return None;
    }
    // half the way from one crossing to the other: `r^2 - d^2`, with no difference of squares
    let half = (proud * (post.radius + away)).sqrt();
    let off = (at - foot).dot(along);
    if off.abs() > half + tolerance {
        return None;
    }
    let line = normal.cross(across.1).unitize().ok()?;
    let rate = line.dot(along);
    if rate.abs() <= EFF_ZERO_SQRT {
        return None;
    }
    Some(at - off / rate * line)
}

/// A corner that moves, and the short edges that go with its move ([`short_edges`]).
type Move = (Corner, Vec<EdgeId>);

/// Which of `corners` move, each with the short edges that go with its move; `None` where two
/// corners share a touch and no short edges join them, as the two ends of a strip of the post that
/// has a face of its own do, or where short edges run round in a ring.
fn moves(k: &Kernel, b: &Brep, corners: &[Corner]) -> Result<Option<Vec<Move>>> {
    let mut found: Vec<Move> = Vec::new();
    let mut taken: Vec<VertexId> = Vec::new();
    for (i, corner) in corners.iter().enumerate() {
        if taken.contains(&corner.vertex) {
            continue;
        }
        let Some((short, reached)) = short_edges(k, b, corner)? else {
            return Ok(None);
        };
        let mut same = corners.iter().skip(i + 1).filter(|other| {
            other.faces == corner.faces && other.touch.distance(corner.touch) <= b.tolerance()
        });
        if same.any(|other| !reached.contains(&other.vertex)) {
            return Ok(None);
        }
        taken.extend(reached);
        // a corner already there is left as it is
        let size = 1.0 + corner.touch.max_dimension();
        let off = vertex::point(b, corner.vertex)?.distance(corner.touch);
        if !short.is_empty() || off > EFF_ZERO * size {
            found.push((*corner, short));
        }
    }
    Ok(Some(found))
}

/// The edges between two crossings that lead from `corner` to every vertex they reach, and those
/// vertices, the corner's first. Each edge comes after those that lead to it, so that taking them
/// out one after the other into the corner's vertex finds it at one end every time. `None` where two
/// of them lead to one vertex.
fn short_edges(
    k: &Kernel,
    b: &Brep,
    corner: &Corner,
) -> Result<Option<(Vec<EdgeId>, Vec<VertexId>)>> {
    let mut short: Vec<EdgeId> = Vec::new();
    let mut reached = vec![corner.vertex];
    let mut next = 0;
    while let Some(&v) = reached.get(next) {
        next += 1;
        for e in vertex::edges(b, v, None)? {
            if short.contains(&e) || !is_short(k, b, corner, e)? {
                continue;
            }
            match edge::other_vertex(b, e, Some(v))? {
                Some(other) if !reached.contains(&other) => {
                    reached.push(other);
                    short.push(e);
                }
                _ => return Ok(None),
            }
        }
    }
    Ok(Some((short, reached)))
}

/// Whether the edge `e` of `b` lies between two of `corner`'s faces and runs from one place between
/// the two crossings there to another, and not the long way round the post: its middle is no
/// farther from the touch than its ends are.
fn is_short(k: &Kernel, b: &Brep, corner: &Corner, e: EdgeId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    if faces.len() != 2 || !faces.iter().all(|f| corner.faces.contains(f)) {
        return Ok(false);
    }
    let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    if !beside(b, corner, from)? || !beside(b, corner, to)? {
        return Ok(false);
    }
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(false);
    };
    let middle = curve.evaluate_point(k, record.interval.evaluate(0.5))?;
    let from = vertex::point(b, from)?.distance(corner.touch);
    let to = vertex::point(b, to)?.distance(corner.touch);
    Ok(middle.distance(corner.touch) <= from.max(to) + b.tolerance())
}

/// Whether the edge `e` of `b` lies between the faces `f` and `g` and no other.
fn between(b: &Brep, e: EdgeId, f: FaceId, g: FaceId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    Ok(faces.len() == 2 && faces.contains(&f) && faces.contains(&g))
}

/// Puts `corner` of `b` at its touch: takes out the edges `short` between the two crossings, in their
/// order, and ends the edges that are left at the touch. A seam of the post that ends there keeps its
/// line, for the caller to turn away. `false` where another edge is no piece of the line or the
/// conic it should be; `b` is then half done, and an error leaves it so too: the caller works on a
/// copy.
fn move_corner(k: &mut Kernel, b: &mut Brep, corner: &Corner, short: &[EdgeId]) -> Result<bool> {
    let v = corner.vertex;
    let [side, post, across] = corner.faces;
    let drawn = edit_brep(k, b, |k, b, scope| {
        let env = &mut *scope.env;
        for &e in short {
            squeeze_edge(k, b, env, e, v)?;
        }
        let mut drawn = Vec::new();
        for e in vertex::edges(b, v, None)? {
            if edge::faces(b, e, None)?.as_slice() == [post] {
                continue;
            }
            let Some(curve) = ended_at_touch(k, b, corner, e)? else {
                return Ok(None);
            };
            drawn.push((e, curve));
        }
        let key_of = env.key_of;
        vertex::set_point(
            b,
            v,
            corner.touch,
            &mut *env.records,
            &mut *env.attributes,
            env.context.as_deref_mut(),
            key_of(EntityRef::Vertex(v)),
            &|vu| key_of(EntityRef::Vertexuse(vu)),
        )?;
        let mut edited = Vec::new();
        for (e, curve) in drawn {
            edge::replace_3d_curve(b, e, Some(curve), env)?;
            edited.push(e);
        }
        Ok(Some(edited))
    })?;
    let Some(edited) = drawn else {
        return Ok(false);
    };
    for e in edited {
        // the edit names a curve's owner by its own identity: back to the body's
        let owner = b.owner_identity(EntityRef::Edge(e));
        let body = brep_ref(b);
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            let _ = c.set_owner(Some(owner), Some(body));
        }
    }
    vertex::refresh_tolerance(b, v, false)?;
    // the post's face is not whole until its seam is turned: the caller checks it then
    for f in [side, across] {
        check(k, b, f)?;
    }
    Ok(true)
}

/// The trimming check of the face `f` of `b`, which makes the trims an edit took away.
fn check(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    let tolerance = b.face(f)?.tolerance;
    check_face(k, b, f, tolerance, None, false)
}

/// The curve of the edge `e` at `corner`, run on or cut back along the line or the conic it is a
/// piece of so that it ends at the touch, and the same way round. `None` where `e` is between other
/// faces, or its middle isn't on that line or conic.
fn ended_at_touch(k: &Kernel, b: &Brep, corner: &Corner, e: EdgeId) -> Result<Option<Curve>> {
    let [side, post, across] = corner.faces;
    let straight = between(b, e, side, across)?;
    if !straight && !between(b, e, post, across)? {
        return Ok(None);
    }
    let (from, to) = edge::start_end_vertices(b, e)?;
    let at_corner = [from, to].map(|v| v == Some(corner.vertex));
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(None);
    };
    let interval = record.interval;
    let point = |fraction: f64| curve.evaluate_point(k, interval.evaluate(fraction));
    let [starts, ends] = at_corner;
    let start = if starts { corner.touch } else { point(0.0)? };
    let end = if ends { corner.touch } else { point(1.0)? };
    let middle = curve.evaluate(k, interval.evaluate(0.5), 1, false, false)?;
    let &[middle, tangent, ..] = middle.as_slice() else {
        return Ok(None);
    };
    let run = Run {
        ends: [start, end],
        closed: starts && ends,
        middle,
        tangent,
        within: record.tolerance.max(b.tolerance()),
    };
    if straight {
        run.line(&interval)
    } else {
        run.conic(k, corner)
    }
}

/// The way an edge runs: its two ends, a point between them and the direction there.
#[derive(Debug, Clone, Copy)]
struct Run {
    ends: [Point3; 2],
    /// Whether the edge starts and ends at the corner.
    closed: bool,
    middle: Point3,
    tangent: Vec3,
    /// How far from its curve the edge may lie.
    within: f64,
}

impl Run {
    /// The segment from end to end over `interval`.
    fn line(&self, interval: &Extent1d) -> Result<Option<Curve>> {
        let [start, end] = self.ends;
        let Ok(along) = (end - start).unitize() else {
            return Ok(None);
        };
        let to = self.middle - start;
        if to.cross(along).length() > self.within || self.tangent.dot(along) <= 0.0 {
            return Ok(None);
        }
        Line::create_line_segment(3, start, end, Some(interval)).map(|line| Some(line.into()))
    }

    /// The arc from end to end through the middle, of the circle or ellipse in which `corner`'s third
    /// plane cuts its post.
    fn conic(&self, k: &Kernel, corner: &Corner) -> Result<Option<Curve>> {
        let post = corner.post;
        let (origin, normal) = corner.across;
        let upright = post.axis.dot(normal);
        if upright.abs() <= EFF_ZERO_SQRT {
            return Ok(None);
        }
        let centre = post.origin + (origin - post.origin).dot(normal) / upright * post.axis;
        // the long axis runs up the third plane, along the post's axis as seen on it
        let slope = post.axis - upright * normal;
        let round = slope.length() <= EFF_ZERO;
        let long_axis = if round {
            let out = self.middle - centre;
            (out - out.dot(normal) * normal).unitize()
        } else {
            slope.unitize()
        };
        let Ok(x) = long_axis else {
            return Ok(None);
        };
        let long = if round {
            post.radius
        } else {
            post.radius / upright.abs()
        };
        let mut y = normal.cross(x);
        // the angle of a point on the conic, and of one off it along a line through the centre
        let angle = |p: Point3, y: Vec3| {
            let out = p - centre;
            det::atan2(out.dot(y) / post.radius, out.dot(x) / long) * (180.0 / PI)
        };
        let on = |degrees: f64, y: Vec3| {
            let (s, c) = det::sin_cos(degrees * (PI / 180.0));
            centre + long * c * x + post.radius * s * y
        };
        // round the way the edge runs
        let (s, c) = det::sin_cos(angle(self.middle, y) * (PI / 180.0));
        if self.tangent.dot(post.radius * c * y - long * s * x) < 0.0 {
            y = -y;
        }
        let [start, end] = self.ends;
        let mut first = angle(start, y);
        if first > 0.0 {
            first -= TURN;
        }
        let past = |p: Point3| (angle(p, y) - first).rem_euclid(TURN);
        let half = past(self.middle);
        let whole = if self.closed { TURN } else { past(end) };
        let near = |p: Point3, degrees: f64| on(degrees, y).distance(p) <= self.within;
        let runs_on_it = half > 0.0
            && half < whole
            && near(start, first)
            && near(self.middle, first + half)
            && near(end, first + whole);
        if !runs_on_it {
            return Ok(None);
        }
        let placement = Axis2Placement::new(centre, x, y);
        let arc = Extent1d::from_min_max(first, first + whole);
        let conic = if round {
            Ellipse::create_canonical_circle(k, &placement, post.radius, Some(&arc), None)?
        } else {
            Ellipse::create_canonical(k, &placement, long, post.radius, Some(&arc), None)?
        };
        Ok(Some(conic.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1e-5;

    fn post(out: f64) -> Round {
        Round {
            origin: Vec3::new(60.0 - out, 92.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 60.0,
        }
    }

    /// The side x = 0, and a top that rises 0.4 along y from 190.
    fn planes() -> [Flat; 2] {
        let up = Vec3::new(0.0, -0.4, 1.0).unitize().unwrap();
        [
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
            (Vec3::new(0.0, 0.0, 190.0), up),
        ]
    }

    #[test]
    fn a_corner_at_either_crossing_goes_to_the_touch() {
        let [side, top] = planes();
        let touch = Vec3::new(0.0, 92.0, 190.0 + 0.4 * 92.0);
        for out in [1e-7_f64, 1e-6, 2e-6, 9e-6] {
            let half = (out * (120.0 - out)).sqrt();
            for y in [92.0 - half, 92.0 + half] {
                let at = Vec3::new(0.0, y, 190.0 + 0.4 * y);
                let found = touch_beside(at, side, post(out), top, TOLERANCE).unwrap();
                assert!(found.distance(touch) <= 1e-11, "{out:e}: {found:?}");
            }
        }
    }

    #[test]
    fn a_corner_elsewhere_or_beside_no_shallow_dip_stays() {
        let [side, top] = planes();
        let at = |y: f64| Vec3::new(0.0, y, 190.0 + 0.4 * y);
        // past the crossings, 0.011 from the touch
        assert!(touch_beside(at(92.012), side, post(1e-6), top, TOLERANCE).is_none());
        // a post that is flush, short of the side, or proud by more than the tolerance
        for out in [0.0, -1e-6, 1.1e-5] {
            assert!(touch_beside(at(92.0), side, post(out), top, TOLERANCE).is_none());
        }
    }

    /// A steep plane that rises away from the side: at the touch the post's own edge on it is off the
    /// line of the two planes by more than the post is proud, and still at the corner. A point at
    /// another height, or on the post's far side, is not.
    #[test]
    fn a_point_of_the_posts_edge_between_the_crossings_is_at_the_corner() {
        let out = 9e-6_f64;
        let [side, _] = planes();
        let up = Vec3::new(-4.0, 0.0, 1.0).unitize().unwrap();
        let steep = (Vec3::new(0.0, 0.0, 190.0), up);
        let beside = |p: Point3| lies_beside(p, side, post(out), steep, TOLERANCE);
        let half = (out * (120.0 - out)).sqrt();
        for y in [92.0 - half, 92.0, 92.0 + half] {
            assert!(beside(Vec3::new(0.0, y, 190.0)), "{y}");
        }
        assert!(beside(Vec3::new(-out, 92.0, 190.0 - 4.0 * out)));
        assert!(!beside(Vec3::new(0.0, 92.0 + 1.1 * half, 190.0)));
        assert!(!beside(Vec3::new(0.0, 92.0, 190.1)));
        let far = 120.0 - out;
        assert!(!beside(Vec3::new(far, 92.0, 190.0 + 4.0 * far)));
    }

    /// A seam is turned opposite the one touch of its post, also where two corners share that at two
    /// heights, and square to both where the post touches two opposite sides.
    #[test]
    fn a_seam_goes_to_the_widest_gap_between_the_touches() {
        let post = post(0.0);
        let near = Vec3::new(0.0, 92.0, 190.0);
        let above = Vec3::new(0.0, 92.0, 300.0);
        let far = Vec3::new(120.0, 92.0, 190.0);
        for touches in [vec![near], vec![near, above]] {
            let from = turned_from(post, near, &touches).unwrap();
            let want = Vec3::new(0.0, 92.0, 0.0);
            assert!(from.distance(want) <= 1e-9, "{from:?}");
        }
        let from = turned_from(post, near, &[near, far]).unwrap();
        let off = from - post.origin;
        assert!(off.x.abs() <= 1e-9, "{from:?}");
        assert!((off.y.abs() - 60.0).abs() <= 1e-9, "{from:?}");
        assert!(turned_from(post, post.origin, &[near]).is_none());
    }

    /// The corner of a post 2e-6 proud with the side x = 0 and a top that rises `tilt` along y.
    fn corner(tilt: f64) -> Corner {
        let up = Vec3::new(0.0, -tilt, 1.0).unitize().unwrap();
        Corner {
            vertex: VertexId::from_index(0),
            faces: [FaceId::from_index(0); 3],
            post: post(2e-6),
            across: (Vec3::new(0.0, 0.0, 190.0), up),
            touch: Vec3::new(0.0, 92.0, 190.0 + tilt * 92.0),
        }
    }

    /// The points of `curve` at these parts of its interval.
    fn points<const N: usize>(k: &Kernel, curve: &Curve, parts: [f64; N]) -> [Point3; N] {
        let interval = curve.natural_interval();
        parts.map(|t| curve.evaluate_point(k, interval.evaluate(t)).unwrap())
    }

    /// The post's whole edge on the top starts and ends at the touch and runs the way it ran, on
    /// the top and the post: a circle on a level top, an ellipse on a sloping one.
    #[test]
    fn a_whole_rim_is_drawn_from_the_touch_round_to_it() {
        let k = Kernel::default();
        for tilt in [0.0, 0.4] {
            let corner = corner(tilt);
            let on_top = |x: f64, y: f64| Vec3::new(x, y, 190.0 + tilt * y);
            let across = on_top(120.0 - 2e-6, 92.0);
            for way in [1.0, -1.0] {
                let run = Run {
                    ends: [corner.touch; 2],
                    closed: true,
                    middle: across,
                    tangent: way * Vec3::new(0.0, 1.0, tilt),
                    within: TOLERANCE,
                };
                let curve = run.conic(&k, &corner).unwrap().unwrap();
                let [start, before, middle, after, end] =
                    points(&k, &curve, [0.0, 0.25, 0.5, 0.75, 1.0]);
                assert!(start.distance(corner.touch) <= TOLERANCE, "{start:?}");
                assert!(end.distance(corner.touch) <= TOLERANCE, "{end:?}");
                assert!(middle.distance(across) <= 1e-9, "{middle:?}");
                // it passes the far point towards +y, so it comes there from -y
                assert!((before.y - 92.0) * way < -1.0, "{way}: {before:?}");
                assert!((after.y - 92.0) * way > 1.0, "{way}: {after:?}");
                for p in [before, after] {
                    let out = Vec3::new(p.x - (60.0 - 2e-6), p.y - 92.0, 0.0);
                    assert!((out.length() - 60.0).abs() <= 1e-9, "{p:?}");
                    assert!(p.distance(on_top(p.x, p.y)) <= 1e-9, "{p:?}");
                }
            }
        }
    }

    /// A quarter of the rim, from the touch to where the post's seam meets the top, and the same one
    /// drawn off the post, which is no piece of the conic.
    #[test]
    fn a_piece_of_a_rim_ends_at_the_touch_and_where_it_did() {
        let k = Kernel::default();
        let corner = corner(0.0);
        let axis = Vec3::new(60.0 - 2e-6, 92.0, 190.0);
        let foot = axis + Vec3::new(0.0, 60.0, 0.0);
        let half = 0.5_f64.sqrt();
        let between = |radius: f64| axis + radius * Vec3::new(-half, half, 0.0);
        let mut run = Run {
            ends: [corner.touch, foot],
            closed: false,
            middle: between(60.0),
            tangent: Vec3::new(half, half, 0.0),
            within: TOLERANCE,
        };
        let curve = run.conic(&k, &corner).unwrap().unwrap();
        let [start, middle, end] = points(&k, &curve, [0.0, 0.5, 1.0]);
        assert!(start.distance(corner.touch) <= TOLERANCE, "{start:?}");
        assert!(middle.distance(between(60.0)) <= 1e-9, "{middle:?}");
        assert!(end.distance(foot) <= 1e-9, "{end:?}");
        run.middle = between(59.0);
        assert!(run.conic(&k, &corner).unwrap().is_none());
    }

    /// A piece of a straight edge runs on to the touch over the interval it had; one that would turn
    /// round, or lies off the line, is refused.
    #[test]
    fn a_straight_edge_runs_on_to_the_touch() {
        let k = Kernel::default();
        let touch = corner(0.0).touch;
        let run = Run {
            ends: [Vec3::new(0.0, 0.0, 190.0), touch],
            closed: false,
            middle: Vec3::new(0.0, 45.0, 190.0),
            tangent: Vec3::new(0.0, 1.0, 0.0),
            within: TOLERANCE,
        };
        let interval = Extent1d::from_min_max(2.0, 5.0);
        let curve = run.line(&interval).unwrap().unwrap();
        let [start, end] = points(&k, &curve, [0.0, 1.0]);
        assert!(start.distance(run.ends[0]) <= 1e-11, "{start:?}");
        assert!(end.distance(touch) <= 1e-11, "{end:?}");
        let turned = Run {
            tangent: -run.tangent,
            ..run
        };
        assert!(turned.line(&interval).unwrap().is_none());
        let off = Run {
            middle: run.middle + Vec3::new(0.0, 0.0, 1e-3),
            ..run
        };
        assert!(off.line(&interval).unwrap().is_none());
    }
}
