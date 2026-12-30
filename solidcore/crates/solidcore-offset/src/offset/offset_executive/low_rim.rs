//! Not upstream (solidcraft#13910): an inset shell whose opening cuts the rounds round it above
//! their middle, but above their inset's highest line too.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`cavity`] | none |
//! | `Wall`, `plan`, `built` (private) | none |
//!
//! **The event.** An open face O on a plane P ends on a round of the radius R whose axis (or
//! ring) lies `h` below P, `h < R`: P cuts the round before it turns level. The round's inset by
//! `t` has the radius `R - t` about the same axis, so it is highest at `h - (R - t)` below P.
//! Once `R - t <= h` it does not cross P: the ordinary offset looks for that crossing, and was
//! refused, or made the wall beside the rim much thinner than asked. Where the round is tangent to O (`R = h`) the ordinary offset knows the event, and
//! lets the rim rise straight up from the inset's highest line; here it does the same.
//!
//! **How it is decided** (`plan`). O's faces beyond are read exactly: a round that lies along P
//! (a cylinder), a round about an axis square to P (a torus), an upright cylinder and a plane.
//! The event is a comparison of the numbers `R`, `h` and `t`.
//!
//! **What is built** (`built`). Between the highest of the rounds' axes and of the edges of the
//! body's other faces, and the lowest of the insets' highest lines, is a level L. Below L the
//! cavity is that of the body cut off at L and opened there, where every inset still crosses
//! the cut. Above it only O's neighbours bound the cavity, each
//! on its own: a round by its inset up to that one's highest line and by the upright wall over it
//! from there on, a plane or an upright cylinder by its inset. So the part above L is the slab
//! between L and P less what lies outside each of them. An arc is taken over the turn from the one
//! neighbour's outward direction to the other's, for past its end the inset of a neighbour still
//! ends at the arc's own inset.
//!
//! The two parts have one section at L: else a face is left there, and the construction
//! declines. That is the proof that no other face of the body, and no concave corner of O, has
//! a part in the cavity above L.
//!
//! **Where it declines** (`None`: the ordinary offset of the whole body runs). No event; O has a
//! hole, or a neighbour of another kind or that O runs into (a concave edge); an arc of more than
//! half a turn, or one that meets another arc at a corner; no room for L; a step refused.
//!
//! Deviations: none (no upstream
//! counterpart). No recursion; the searches are bounded by the body's faces and O's edges.

use super::cancel::privately;
use super::clip::{edge_hull, face_hull, projection};
use super::consumed::Plane;
use super::covered_opening::{hollow, openings, solid, Opening};
use super::isolated;
use super::p2::{OffsetNotifications, ShellOptions};
use super::past_opening::{as_it_came, on_plane, Side};
use crate::blend::fillet_section::station::as_b_spline;
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::math::{gamma, NOW};
use crate::primitive::api_primitives::{create_box, create_cylinder_on, create_torus};
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::sweep::directed;
use crate::topology::brep::{p1 as bp1, p5 as bp5};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::low_rim";

/// What bounds the cavity beside one edge of the open face, above the level L (module docs).
#[derive(Clone, Copy, Debug)]
enum Wall {
    /// A plane's inset, its normal out of the cavity.
    Flat { origin: Point3, out: Vec3 },
    /// The inset, of the radius `radius`, of a round about the line through `axis` along
    /// `along`, on the side `out` of it; from its highest line up, the plane through the axis.
    Straight {
        axis: Point3,
        along: Vec3,
        out: Vec3,
        radius: f64,
    },
    /// The same of a round about the ring of the radius `ring` round `centre` (`radius` is 0
    /// for an upright cylinder's inset, of the radius `ring`), between the two planes through
    /// the centre whose normals into the arc are `sides`: `None` for a whole ring.
    Arc {
        centre: Point3,
        ring: f64,
        radius: f64,
        sides: Option<[Vec3; 2]>,
    },
}

/// A neighbour of the open face at one of its edges, before the walls beside it are known.
#[derive(Clone, Copy, Debug)]
struct Beside {
    wall: Wall,
    /// The radius of the round itself and the height of its axis over P (below zero);
    /// `None` for a plane and an upright cylinder.
    round: Option<(f64, f64)>,
    /// The vertices of the edge.
    ends: [VertexId; 2],
}

/// What is to be built (module docs).
struct Plan {
    walls: Vec<Wall>,
    /// The level L, as a height over P (below zero).
    level: f64,
    /// A point of the body and a length from it that holds the whole body.
    middle: Point3,
    reach: f64,
}

/// The height of `q` over `p`.
fn height(p: Plane, q: Point3) -> f64 {
    p.normal.dot(q - p.origin)
}

/// `v` without its part along the unit vector `up`.
fn level_part(v: Vec3, up: Vec3) -> Vec3 {
    v - up * v.dot(up)
}

/// Visits the points of a hull of face `f`: [`face_hull`]'s, else the control points of its
/// surface over its domain. `false` where there is no hull.
fn hull(k: &Kernel, b: &Brep, f: FaceId, visit: &mut impl FnMut(Point3) -> bool) -> Result<bool> {
    if face_hull(k, b, f, visit)? {
        return Ok(true);
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(false);
    };
    let (uv, natural) = (face2::uv_domain(b, f)?, form.natural_uv_domain());
    let inside = uv.min().x >= natural.min().x
        && uv.max().x <= natural.max().x
        && uv.min().y >= natural.min().y
        && uv.max().y <= natural.max().y;
    let patch = if inside {
        form.copy_sub_patch(&uv)?
    } else {
        form.into_owned()
    };
    let Some(net) = patch.gw_nurb() else {
        return Ok(false);
    };
    let mut any = false;
    for &c in net.rows().flatten() {
        #[allow(clippy::float_cmp)] // the "no weight" marker, as stored
        let weighted = c.w != NOW;
        let q = c.to_euclid();
        if weighted && !(c.w > 0.0 && c.w.is_finite()) || !q.length().is_finite() || !visit(q) {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

/// How face `f` bounds the cavity beside the edge `e` of the open face on `p`, whose corners
/// are `corners` (module docs); `None` for a face of another kind, or one the open face runs
/// into.
fn beside(
    k: &Kernel,
    b: &mut Brep,
    (f, e): (FaceId, EdgeId),
    p: Plane,
    corners: &[Point3],
    wall: f64,
) -> Result<Option<Beside>> {
    let (Some(v), Some(w)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let ends = [v, w];
    let (up, at, tolerance) = (p.normal, b.vertex(v)?.point, b.tolerance());
    let Some(outer) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let found = analytic_of(k, surface, tolerance)?.filter(|r| r.exact);
    let Some(shape) = found.map(|r| r.implicit) else {
        return Ok(None);
    };
    let normal = face_normal_at_vertex(k, b, v, f, outer)?.value;
    // the open face lies on the side of `at` that `out` points away from
    let within = |out: Vec3| corners.iter().all(|&c| (c - at).dot(out) <= tolerance);
    let square = |axis: Vec3| axis.cross(up).length() <= gamma(64);
    let found = |wall, round| Some(Beside { wall, round, ends });
    Ok(match shape {
        Implicit::Plane { origin, normal: n } => {
            let n = n.unitize()?;
            let out = if n.dot(normal) < 0.0 { -n } else { n };
            let across = level_part(out, up);
            if across.length() <= gamma(64) || !within(across.unitize()?) {
                return Ok(None);
            }
            let origin = origin - out * wall;
            found(Wall::Flat { origin, out }, None)
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        } => {
            let along = axis.unitize()?;
            let from = level_part(at - origin, along);
            let (inset, outward) = (radius - wall, normal.dot(from) > 0.0);
            if !outward || inset <= tolerance {
                return Ok(None);
            }
            if square(along) {
                let arc = Wall::Arc {
                    centre: origin,
                    ring: inset,
                    radius: 0.0,
                    sides: None,
                };
                return Ok(found(arc, None));
            }
            if along.dot(up).abs() > gamma(64) {
                return Ok(None);
            }
            let side = along.cross(up).unitize()?;
            let mut outs = [side, -side]
                .into_iter()
                .filter(|&out| from.dot(out) >= -tolerance && within(out));
            let (Some(out), None) = (outs.next(), outs.next()) else {
                return Ok(None);
            };
            let straight = Wall::Straight {
                axis: origin,
                along,
                out,
                radius: inset,
            };
            found(straight, Some((radius, height(p, origin))))
        }
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } if square(axis.unitize()?) => {
            let from = level_part(at - centre, up);
            let inset = minor - wall;
            let ring_point = centre + from.unitize()? * major;
            let outward = normal.dot(at - ring_point) > 0.0 && from.length() >= major - tolerance;
            if !outward || inset <= tolerance || major <= tolerance {
                return Ok(None);
            }
            let arc = Wall::Arc {
                centre,
                ring: major,
                radius: inset,
                sides: None,
            };
            found(arc, Some((minor, height(p, centre))))
        }
        _ => None,
    })
}

/// The planes at the two ends of the arc about `centre` that edge `e` of the open face is
/// (module docs), `next` holding the neighbours at its two ends. `None` where the arc is not
/// to be used.
fn arc_sides(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    up: Vec3,
    centre: Point3,
    next: [(VertexId, Wall); 2],
) -> Result<Option<[Vec3; 2]>> {
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, record.interval.evaluate(0.5))?;
    let toward = level_part(middle - centre, up).unitize()?;
    let mut sides = Vec::with_capacity(2);
    let mut directions = Vec::with_capacity(2);
    for (v, wall) in next {
        let vertex = b.vertex(v)?;
        let from = level_part(vertex.point - centre, up);
        // how far a direction may be off by the vertex's place
        let slack = (b.tolerance().max(vertex.tolerance) / from.length()).max(gamma(64));
        let end = from.unitize()?;
        // the way round from the middle to this end
        let round = up.cross(toward);
        let turn = if round.dot(end) < 0.0 { -1.0 } else { 1.0 };
        let on = up.cross(end) * turn;
        let last = match wall {
            Wall::Flat { out, .. } | Wall::Straight { out, .. } => {
                let out = level_part(out, up).unitize()?;
                // the outline turns on at the corner, or is smooth there
                if out.dot(on) < -slack || out.dot(end) <= 0.0 {
                    return Ok(None);
                }
                out
            }
            Wall::Arc { centre: other, .. } => {
                let there = level_part(vertex.point - other, up).unitize()?;
                if there.cross(end).length() > slack || there.dot(end) <= 0.0 {
                    return Ok(None);
                }
                end
            }
        };
        if last.dot(toward) < -slack {
            return Ok(None);
        }
        directions.push((last, slack));
        sides.push(up.cross(last) * -turn);
    }
    let (&[first, second], &[(_, a), (last, c)]) = (sides.as_slice(), directions.as_slice()) else {
        return Ok(None);
    };
    // no more than half a turn: each end lies on the arc's side of the plane at the other
    let half = first.dot(last) >= -(a + c) && first.dot(toward) > 0.0 && second.dot(toward) > 0.0;
    Ok(half.then_some([first, second]))
}

/// The construction at the open face `o` on `p`, where its event is there (module docs, "How
/// it is decided" and "Where it declines"). Read on a copy, as a vertex's normal may build UV
/// points.
fn plan(k: &Kernel, b: &Brep, o: FaceId, p: Plane, wall: f64) -> Result<Option<Plan>> {
    if face2::loops(b, o, false, None)?.len() != 1 {
        return Ok(None);
    }
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let tolerance = b.tolerance();
    let rim = face4::edges(b, o, None, false, None)?;
    let mut corners = Vec::new();
    for &e in &rim {
        if let Some(v) = edge::start_vertex(b, e)? {
            corners.push(b.vertex(v)?.point);
        }
        if let Some(v) = edge::end_vertex(b, e)? {
            corners.push(b.vertex(v)?.point);
        }
    }
    let (mut found, mut neighbours) = (Vec::new(), Vec::new());
    for &e in &rim {
        k.check_cancelled(OP)?;
        let &[g, h] = edge::faces(b, e, None)?.as_slice() else {
            return Ok(None);
        };
        let f = if g == o { h } else { g };
        if f == o {
            return Ok(None);
        }
        let Some(beside) = beside(k, &mut probe, (f, e), p, &corners, wall)? else {
            return Ok(None);
        };
        found.push(beside);
        neighbours.push(f);
    }
    // the event, and the room for the level L
    let (mut event, mut low, mut high) = (false, f64::NEG_INFINITY, 0.0_f64);
    for (radius, axis) in found.iter().filter_map(|n| n.round) {
        let crown = axis + radius - wall;
        event |= crown <= tolerance && axis + radius > tolerance;
        low = low.max(axis);
        high = high.min(crown);
    }
    if !event {
        return Ok(None);
    }
    let Some(&middle) = corners.first() else {
        return Ok(None);
    };
    let mut reach = 0.0_f64;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if !hull(k, b, f, &mut |q| {
            reach = reach.max((q - middle).length());
            reach.is_finite()
        })? {
            return Ok(None);
        }
        if neighbours.contains(&f) {
            for e in face4::edges(b, f, None, false, None)? {
                for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                    .into_iter()
                    .flatten()
                {
                    let vertex = b.vertex(v)?;
                    if height(p, vertex.point) > tolerance.max(vertex.tolerance) {
                        return Ok(None);
                    }
                }
            }
        } else if f != o {
            // its edges alone: a face that bulges up over them past L leaves the two parts'
            // sections there apart ([`built`])
            for e in face4::edges(b, f, None, false, None)? {
                if !edge_hull(k, b, e, &mut |q| {
                    low = low.max(projection(q, p.origin, p.normal).1);
                    low.is_finite()
                })? {
                    return Ok(None);
                }
            }
        }
    }
    // (a level nearer to an axis or a highest line than this makes slivers there)
    if high - low <= tolerance * 32.0 {
        return Ok(None);
    }
    let mut walls: Vec<Wall> = Vec::new();
    for (i, (&e, own)) in rim.iter().zip(&found).enumerate() {
        let wall = match own.wall {
            Wall::Arc {
                centre,
                ring,
                radius,
                ..
            } if found.len() > 1 => {
                let mut next = own.ends.map(|v| (v, None));
                for (j, other) in found.iter().enumerate() {
                    for (v, wall) in &mut next {
                        if j != i && other.ends.contains(v) {
                            *wall = Some(other.wall);
                        }
                    }
                }
                let [(v, Some(before)), (w, Some(after))] = next else {
                    return Ok(None);
                };
                let next = [(v, before), (w, after)];
                let Some(sides) = arc_sides(k, b, e, p.normal, centre, next)? else {
                    return Ok(None);
                };
                Wall::Arc {
                    centre,
                    ring,
                    radius,
                    sides: Some(sides),
                }
            }
            wall => wall,
        };
        walls.push(wall);
    }
    Ok(Some(Plan {
        walls,
        level: low.midpoint(high),
        middle,
        reach,
    }))
}

/// `a` less `b`, a step of the construction.
fn less(k: &mut Kernel, a: Brep, b: Brep) -> Result<Brep> {
    solid(as_it_came(k, |k| {
        privately(k, |k| boolean_difference(k, a, b))
    })?)
}

/// The box beyond the plane through `origin` with the normal `out`, `size` to every side of
/// `middle`.
fn beyond(k: &mut Kernel, origin: Point3, out: Vec3, middle: Point3, size: f64) -> Result<Brep> {
    let out = out.unitize()?;
    let base = middle - out * out.dot(middle - origin);
    let reference = if out.x.abs() <= out.y.abs() && out.x.abs() <= out.z.abs() {
        Vec3::X
    } else if out.y.abs() <= out.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let u = out.cross(reference).unitize()?;
    let v = out.cross(u).unitize()?;
    let corner = Point3::new(-size, -size, 0.0);
    let mut made = create_box(k, corner, size * 2.0, size * 2.0, size)?;
    let placement = Axis2Placement::from_stored(base, u, v);
    bp5::transform(k, &mut made, &placement, None, false)?;
    Ok(made)
}

/// The solid whose rim is the outer half of the tube of the radius `radius` round the ring
/// `ring` (no larger than `radius`, where a whole tube would cross its axis), filled in to the
/// axis `up` through `centre`: that half, closed by two flat discs. `x` is a unit direction
/// square to `up`.
fn barrel(
    k: &mut Kernel,
    centre: Point3,
    up: Vec3,
    x: Vec3,
    ring: f64,
    radius: f64,
) -> Result<Brep> {
    let (low, high) = (centre - up * radius, centre + up * radius);
    let mut frame = Axis2Placement::IDENTITY;
    frame.set_canonical(centre + x * ring, -up, x)?;
    let half = NurbCircleParam::Quadratic;
    let rim = BSplineCurve::create_circle_segment(3, &frame, radius, 0.0, 180.0, half)?;
    let section = [
        Curve::from(directed::segment_apart(low, low + x * ring, 1e-9)?),
        Curve::from(rim),
        Curve::from(directed::segment_apart(high + x * ring, high, 1e-9)?),
        Curve::from(directed::segment_apart(high, low, 1e-9)?),
    ];
    let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
    directed::revolve(k, &refs, centre, up, 360.0, true)
}

/// What lies outside `wall`: more than `size` past `middle`, but no farther than a few times
/// that.
fn outside(k: &mut Kernel, wall: Wall, up: Vec3, middle: Point3, size: f64) -> Result<Brep> {
    match wall {
        Wall::Flat { origin, out } => beyond(k, origin, out, middle, size),
        Wall::Straight {
            axis,
            along,
            out,
            radius,
        } => {
            let past = beyond(k, axis, out, middle, size)?;
            let nearest = axis + along * along.dot(middle - axis);
            // the seam lies inside, away from what is left of the cylinder's wall
            let x = -out;
            let frame =
                Axis2Placement::from_stored(nearest - along * (size * 2.0), x, along.cross(x));
            let round = create_cylinder_on(k, &frame, radius, size * 4.0)?;
            less(k, past, round)
        }
        Wall::Arc {
            centre,
            ring,
            radius,
            sides,
        } => {
            let foot = centre + up * up.dot(middle - centre);
            let x = match sides {
                // the seam lies across from the arc
                Some([a, c]) => {
                    let toward = a + c;
                    let toward = if toward.length() > gamma(64) {
                        toward
                    } else {
                        a
                    };
                    -toward.unitize()?
                }
                None => up
                    .cross(if up.x.abs() < 0.5 { Vec3::X } else { Vec3::Y })
                    .unitize()?,
            };
            let mut past = beyond(k, foot - up * size, up, foot, size * 2.0)?;
            for side in sides.into_iter().flatten() {
                let other = beyond(k, centre, -side, foot, size * 4.0)?;
                past = less(k, past, other)?;
            }
            let y = up.cross(x);
            let frame = Axis2Placement::from_stored(foot - up * (size * 3.0), x, y);
            let core = create_cylinder_on(k, &frame, ring, size * 6.0)?;
            past = less(k, past, core)?;
            if radius > 0.0 {
                let round = if ring > radius {
                    let mut tube = create_torus(k, Point3::new(0.0, 0.0, 0.0), ring, radius)?;
                    let frame = Axis2Placement::from_stored(centre, x, y);
                    bp5::transform(k, &mut tube, &frame, None, false)?;
                    tube
                } else {
                    barrel(k, centre, up, x, ring, radius)?
                };
                past = less(k, past, round)?;
            }
            Ok(past)
        }
    }
}

/// The cavity `plan` describes at the opening on `p` of `source`, whose other openings are
/// `others`; `None` where the two parts' sections differ (module docs).
fn built(
    k: &mut Kernel,
    source: &Brep,
    (p, others): (Plane, &[Plane]),
    plan: &Plan,
    options: ShellOptions,
) -> Result<Option<Brep>> {
    let (up, middle, size) = (p.normal, plan.middle, plan.reach * 2.0);
    let level = Plane {
        origin: p.origin + up * plan.level,
        normal: up,
    };
    let over = beyond(k, level.origin, up, middle, size)?;
    let whole = source.clone_standing_for_self_keeping_definitions()?;
    let part = less(k, whole, over)?;
    let mut open = Vec::new();
    for f in bp1::faces(&part, None)? {
        for &at in others.iter().chain([&level]) {
            if on_plane(&part, f, at, part.tolerance())? == Some(true) {
                open.push(f);
            }
        }
    }
    let low = hollow(k, Side { part, open }, options)?;
    let slab = beyond(k, level.origin, up, middle, size)?;
    let over = beyond(k, p.origin, up, middle, size * 2.0)?;
    let mut high = less(k, slab, over)?;
    for &wall in &plan.walls {
        k.check_cancelled(OP)?;
        let tool = outside(k, wall, up, middle, size * 2.0)?;
        high = less(k, high, tool)?;
    }
    let mut both = solid(as_it_came(k, |k| {
        privately(k, |k| boolean_union(k, low, high))
    })?)?;
    for f in bp1::faces(&both, None)? {
        if on_plane(&both, f, level, both.tolerance())?.is_some() {
            return Ok(None);
        }
    }
    joined_at(k, &mut both, level)?;
    solid(both).map(Some)
}

/// Takes out the edges `both`'s two parts left on `level` between pieces of one surface, and the
/// vertices there, so that each inset is one face, as in a cavity made in one go. Where a round's
/// inset just touches the opening and stayed in two pieces, taking the cavity out of the body could
/// fail, depending on how the opening's plane was placed.
fn joined_at(k: &mut Kernel, both: &mut Brep, level: Plane) -> Result<()> {
    let tolerance = both.tolerance();
    let lies = |at: Point3| height(level, at).abs() <= tolerance;
    let mut edges = Vec::new();
    for e in bp1::edges(both, None)? {
        if !edge_hull(k, both, e, &mut |at| lies(at))? {
            edges.push(e);
        }
    }
    let mut vertices = Vec::new();
    for v in bp1::vertices(both, None)? {
        if !lies(vertex::point(both, v)?) {
            vertices.push(v);
        }
    }
    bp5::remove_splits_of_one_surface(k, both, Some(&edges), Some(&vertices))
}

/// The cavity of the inset shell of `source` (`open` kept, `options` inward) where the inset of a
/// round beside an opening ends below that opening, registered with `caller` as the offset's
/// result (module docs). `None` where it declines; `source` is then as it came.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the attribute stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    let made = match made(k, source, open, options) {
        Ok(made) => made,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(made) = made else {
        return Ok(None);
    };
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(made, caller).map(Some)
}

/// [`cavity`], not yet registered.
fn made(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    let Some(found) = openings(k, source, open)? else {
        return Ok(None);
    };
    for Opening { plane, faces } in &found {
        let &[o] = faces.as_slice() else {
            continue;
        };
        let Some(plan) = plan(k, source, o, *plane, wall)? else {
            continue;
        };
        let others: Vec<Plane> = found
            .iter()
            .filter(|other| !other.faces.contains(&o))
            .map(|other| other.plane)
            .collect();
        return built(k, source, (*plane, &others), &plan, options);
    }
    Ok(None)
}
