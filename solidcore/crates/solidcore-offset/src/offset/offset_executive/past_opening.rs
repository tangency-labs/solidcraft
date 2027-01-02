//! Not upstream (solidcore#3454): an inset shell whose opening's plane the body passes
//! through, where an edge's inset passes that plane.
//!
//! Upstream: none (regularized inner offsets).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`cavity`] | none |
//! | [`wall_deep_cavity`] | none |
//! | `passes_opening` (private) | none |
//! | `sides` (private) | none |
//! | `side_cavity` (private) | none |
//!
//! **The event.** The open faces lie on a plane P, the body reaches past P, and a concave
//! edge E on the body's side of P, parallel to P, is the side towards P of a plane face
//! N1, where it meets a face N2 on a plane, cone or cylinder whose material hides the line of
//! N1 and P (a cylinder joined across the end wall of a notch, lying through the
//! opening's plane: the wall ends on the cylinder, above P). Inset by the wall, N1's
//! plane between E and P lies wholly outside N2's inset, so the two insets meet beyond P
//! or not at all. The cavity has no edge there: N1's inset runs down to P and ends on it,
//! along an edge with the opening that the input does not have, and N2's inset closes
//! round beyond P. An offset that gives each face the loops its input face has puts E's
//! offset beyond P, where N2's inset covers a strip twice and the faces across N2's ends
//! cross themselves; that body was refused as no manifold solid.
//!
//! **How it is decided** (`passes_opening`), before anything is offset. Every open face
//! lies on one plane P and no other face of the body does (one facing as the opening
//! would be a second opening, one facing the other way an underside on P); the body
//! reaches past P, and only in faces that pass through it (each face whose hull reaches
//! beyond has a vertex on the body's side) or lie on the surface of one that does (the
//! piece a seam splits off): no other face lies wholly beyond, where its inset could come
//! back through P under the near side's cavity; E is concave, its hull points lie at one
//! height over P within the tolerance, and no hull point of N1 is nearer P, so N1's
//! plane runs on across E towards P inside the material;
//! E's hull points, moved onto N1's inset, lie on the body's side of P by more
//! than the tolerance; and the box of those points and of their drops along N1's inset
//! onto P is proved past N2's inset surface, on the side away from N2's material
//! ([`reach::beyond_surface`]: the surface's implicit equation over the box, in rounded
//! interval arithmetic).
//!
//! **What is built.** The source of the inner offset is cut at P (`sides`,
//! [`clip::cutter_beyond`]) and each side is inset as a body of its own, open on P: the
//! body's side at the faces that hold the opening, the far side at the cut. Each side
//! lies on one side of its opening, so an inset face that passes P is cut there by the
//! merge (`piecewise_merge` intersects an open face with a neighbour whose offset passes
//! through its plane) and its part beyond bounds no region. Before its inset each side's
//! seams are turned clear of the features on its rims (`side_cavity`): the cut gives a side
//! rims the whole body's turn did not see. The two cavities are united: where both reach P,
//! their faces on it meet and go. The shell's difference takes the input as it is.
//!
//! **Where it declines** (`None`: the ordinary offset of the whole body runs, and says
//! why a shell is refused). No event is proved; the cut leaves a side that is no solid or
//! has no face on P; a side cannot be read or copied for its seams' turn (a turn that fails
//! leaves that face's seam where it was), or its inset is refused or leaves no cavity; or the
//! united cavity keeps a face on P that faces the body's side. Such a face is the far side's
//! cavity ending on P under material whose own inset left no cavity there: a wall thinner
//! than the one asked for, which a face of the body's side close to P makes (the far side's
//! inset does not know that face).
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by
//! the body's faces and edges.

use super::cancel::privately;
use super::clip::{cutter_beyond, edge_hull, face_hull, projection};
use super::consumed::{plane, Plane};
use super::p2::{inset_surface, OffsetNotifications, ShellOptions};
use super::step_gaps::LoopGaps;
use super::{isolated, reach};
use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use crate::error::{ignored, Result};
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::offset::shell_seams::{seams_clear_of_loops, Clearance};
use crate::offset::thin_features::TANGENT_DEG;
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::past_opening";

/// How face `f` of `b` lies on `p`: facing as `p` does (`Some(true)`) or the other way
/// (`Some(false)`); `None` for a face on another plane or surface. The normals are unit
/// vectors, parallel where their cross product is rounding; the face's plane is on `p`
/// where its origin is, within `tolerance`.
pub(super) fn on_plane(b: &Brep, f: FaceId, p: Plane, tolerance: f64) -> Result<Option<bool>> {
    let Some(q) = plane(b, f)? else {
        return Ok(None);
    };
    if q.normal.cross(p.normal).length() > gamma(64) {
        return Ok(None);
    }
    let (lower, upper) = projection(q.origin, p.origin, p.normal);
    let on = lower.is_finite() && upper.is_finite() && lower >= -tolerance && upper <= tolerance;
    Ok(on.then_some(q.normal.dot(p.normal) > 0.0))
}

/// The plane of the opening: the open faces' plane, facing out of the body, where every
/// face of `open` lies on it and no other face of `b` does.
pub(super) fn opening_plane(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Option<Plane>> {
    let Some(p) = open.first().map(|&f| plane(b, f)).transpose()?.flatten() else {
        return Ok(None);
    };
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let lies = on_plane(b, f, p, b.tolerance())?;
        if lies != open.contains(&f).then_some(true) {
            return Ok(None);
        }
    }
    Ok(Some(p))
}

/// Whether `b` reaches past `p`, and only in faces that pass through it or lie on the
/// surface of one that does: a face's hull ([`face_hull`]) reaches more than the tolerance
/// beyond `p`, and each such face has a vertex on the body's side, by more than the
/// vertex's tolerance and the body's, or is the same analytic surface as one that has
/// (the piece a seam splits off a cylinder that passes through `p`). `false` too for a
/// face without a hull.
fn reaches_past(k: &Kernel, b: &Brep, open: &[FaceId], p: Plane) -> Result<bool> {
    let mut through: Vec<FaceId> = Vec::new();
    let mut beyond: Vec<(FaceId, Extent3d)> = Vec::new();
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if open.contains(&f) {
            continue;
        }
        let mut top = f64::NEG_INFINITY;
        let mut held: Option<Extent3d> = None;
        let bounded = face_hull(k, b, f, &mut |q| {
            let (_, upper) = projection(q, p.origin, p.normal);
            top = top.max(upper);
            match held.as_mut() {
                Some(held) => held.add_point(q),
                None => held = Some(Extent3d::from_points(q, q)),
            }
            upper.is_finite()
        })?;
        let (true, Some(held)) = (bounded, held) else {
            return Ok(false);
        };
        if top <= b.tolerance() {
            continue;
        }
        let mut inside = false;
        for e in face4::edges(b, f, None, false, None)? {
            for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                .into_iter()
                .flatten()
            {
                let vertex = b.vertex(v)?;
                let (_, upper) = projection(vertex.point, p.origin, p.normal);
                inside |= upper < -(b.tolerance() + vertex.tolerance);
            }
        }
        if inside {
            through.push(f);
        } else {
            beyond.push((f, held));
        }
    }
    for (f, held) in beyond {
        k.check_cancelled(OP)?;
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        let mut continues = false;
        for &g in &through {
            if let Some(other) = b.face(g)?.surface.as_ref() {
                continues |=
                    surface.same_analytic_surface(other, b.tolerance(), &held) == Some(true);
            }
        }
        if !continues {
            return Ok(false);
        }
    }
    Ok(!through.is_empty())
}

/// Whether the inset by `wall` of edge `e` of `b`, between the plane face `n1` and `n2`,
/// passes the opening's plane `p` (module docs): `e` is concave, parallel to `p` and
/// `n1`'s side towards it, `e` moved onto `n1`'s inset lies on the body's side of `p`,
/// and from there down to `p` that inset lies past `n2`'s.
fn inset_passes(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    [n1, n2]: [FaceId; 2],
    p: Plane,
    wall: f64,
) -> Result<bool> {
    let Some(side) = plane(b, n1)? else {
        return Ok(false);
    };
    // along `n1`'s plane towards `p`, rising by `slope` over `p` per unit: none where the
    // two planes are parallel
    let along = p.normal - side.normal * side.normal.dot(p.normal);
    let slope = along.dot(p.normal);
    if slope.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(false);
    }
    let tolerance = b.tolerance().max(b.edge(e)?.tolerance);
    let (mut nearest, mut farthest) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut strip: Option<Extent3d> = None;
    let inside = edge_hull(k, b, e, &mut |q| {
        let (lower, upper) = projection(q, p.origin, p.normal);
        nearest = nearest.max(upper);
        farthest = farthest.min(lower);
        let moved = q - side.normal * wall;
        let (_, upper) = projection(moved, p.origin, p.normal);
        if upper.partial_cmp(&-tolerance) != Some(core::cmp::Ordering::Less) {
            return false;
        }
        let height = p.normal.dot(moved - p.origin);
        let dropped: Point3 = moved - along * (height / slope);
        match strip.as_mut() {
            Some(held) => {
                held.add_point(moved);
                held.add_point(dropped);
            }
            None => strip = Some(Extent3d::from_points(moved, dropped)),
        }
        true
    })?;
    let (true, Some(strip)) = (inside, strip) else {
        return Ok(false);
    };
    // `e` runs parallel to `p` and is `n1`'s side towards it (no point of `n1` is nearer
    // `p`): from `e` towards `p`, `n1`'s plane leaves `n1` across `e`
    let behind = nearest - farthest <= tolerance
        && face_hull(k, b, n1, &mut |q| {
            projection(q, p.origin, p.normal).1 <= nearest + tolerance
        })?;
    if !behind {
        return Ok(false);
    }
    // and concave: `n1`'s plane runs on past it inside the material (a convex edge's
    // faces are cut back to their mitre, which lies on `n1`'s own side of `e`). Read at
    // five points of the edge, as `thin_features` reads the edges round a feature; the read
    // holds for the whole edge wherever the event is proved below: `e` runs at one height
    // on `n1`'s plane, so it is a straight segment, and the proof takes only an `n2` whose
    // inset is a plane, cone or cylinder, whose normal is the same all along such a line.
    let Some(own) = face2::outer_faceuse(b, n1)? else {
        return Ok(false);
    };
    let mut used = None;
    for u in edge::edgeuses(b, e, None, None)? {
        if eu1::faceuse(b, u)? == Some(own) {
            used = Some(u);
        }
    }
    let Some(used) = used else {
        return Ok(false);
    };
    if eu2::is_convex_radial_sector(k, b, used, 5, false, TANGENT_DEG)? {
        return Ok(false);
    }
    let Some(inset) = inset_surface(k, b, n2, wall, b.tolerance())? else {
        return Ok(false);
    };
    let (Some(v), Some(outer)) = (edge::start_vertex(b, e)?, face2::outer_faceuse(b, n2)?) else {
        return Ok(false);
    };
    let outward = face_normal_at_vertex(k, b, v, n2, outer)?.value;
    let at = b.vertex(v)?.point;
    reach::beyond_surface(k, &inset, at, outward, &strip, tolerance)
}

/// The opening's plane where the inset by `wall` of an edge of `b` passes it (module
/// docs, "How it is decided"); `None` where none is proved to. The edges are read on a
/// measurement copy, made once the body is known to reach past the plane: reading an
/// edge's sector and a vertex's normal may build UV points, which the ordinary offset
/// must not inherit where the construction declines.
fn passes_opening(k: &Kernel, b: &Brep, open: &[FaceId], wall: f64) -> Result<Option<Plane>> {
    let Some(p) = opening_plane(k, b, open)? else {
        return Ok(None);
    };
    if !reaches_past(k, b, open, p)? {
        return Ok(None);
    }
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    for e in bp1::edges(&probe, None)? {
        k.check_cancelled(OP)?;
        let &[a, c] = edge::faces(&probe, e, None)?.as_slice() else {
            continue;
        };
        if open.contains(&a) || open.contains(&c) {
            continue;
        }
        if inset_passes(k, &mut probe, e, [a, c], p, wall)?
            || inset_passes(k, &mut probe, e, [c, a], p, wall)?
        {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Runs `f` and hands the kernel's `doing_boolean` back as it came: a Boolean leaves it set
/// on its error exits (`OffsetExecutive::shell_brep` in `p2.rs` hands it back for that), and a
/// declined construction must leave the ordinary offset the kernel it would have had.
pub(in crate::offset) fn as_it_came<T>(
    k: &mut Kernel,
    f: impl FnOnce(&mut Kernel) -> Result<T>,
) -> Result<T> {
    let doing_boolean = k.context.doing_boolean();
    let result = f(k);
    k.context.set_doing_boolean(doing_boolean);
    result
}

/// One side of the opening's plane: the part of the body there, and its faces on the
/// plane, which its inset keeps open.
pub(super) struct Side {
    pub(super) part: Brep,
    pub(super) open: Vec<FaceId>,
}

/// `b` cut at `p`: its part on the body's side with the faces on `p` that face as the
/// opening, or (`beyond`) its part beyond with the faces on `p` that face the other way (the
/// cut). `None` where the cut is not made, or leaves a part that is no solid or has no such
/// face.
pub(super) fn side(k: &mut Kernel, b: &Brep, p: Plane, beyond: bool) -> Result<Option<Side>> {
    let Some(cutter) = cutter_beyond(k, b, p)? else {
        return Ok(None);
    };
    let whole = b.clone_standing_for_self_keeping_definitions()?;
    let cut = as_it_came(k, |k| {
        privately(k, |k| {
            if beyond {
                boolean_intersection(k, whole, cutter)
            } else {
                boolean_difference(k, whole, cutter)
            }
        })
    });
    let mut part = match cut {
        Ok(part) => part,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    part.refresh_cached_topology();
    if !is_manifold_solid(&part)? {
        return Ok(None);
    }
    let mut open = Vec::new();
    for f in bp1::faces(&part, None)? {
        if on_plane(&part, f, p, part.tolerance())? == Some(!beyond) {
            open.push(f);
        }
    }
    Ok((!open.is_empty()).then_some(Side { part, open }))
}

/// Both sides of `b` cut at `p` ([`side`]), the body's first.
fn sides(k: &mut Kernel, b: &Brep, p: Plane) -> Result<Option<[Side; 2]>> {
    let Some(near) = side(k, b, p, false)? else {
        return Ok(None);
    };
    Ok(side(k, b, p, true)?.map(|far| [near, far]))
}

/// `r` where it is made, `None` where its step is refused for a reason of its own: the
/// construction declines then. A cancellation, or an unported step, stays an error.
pub(super) fn declined(r: Result<Brep>) -> Result<Option<Brep>> {
    match r {
        Ok(made) => Ok(Some(made)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The private cavity of one side (module docs, "What is built"). The seams of the side's
/// cones, cylinders, spheres and surfaces of revolution are first turned clear of the
/// features that break their rims, and its seam splits joined ([`Clearance::Features`], the
/// turn the shell's own retry makes on the whole body, `shell_with_rim_clearance` in
/// `p2.rs`): the cut gives the side rims on P that the whole body does not have, and the
/// seams were placed for the whole body. The turn is made every time, not tried after a
/// refusal: the cut is the event that calls for it. With the whole body's seams, the inset of
/// the body's side of solidcore#3454's part (a cylinder joined across a notch's end wall) was
/// refused at walls 0.375 to 0.62 mm ("the offset of face 4 leaves a gap"); with its own it
/// builds. The turned faces are the side's, from which only the cavity is made, so nothing is
/// turned back.
///
/// # Errors
///
/// A refusal of the inset or of the turn, a cancellation or an unported step.
pub(super) fn side_cavity(k: &mut Kernel, side: Side, options: ShellOptions) -> Result<Brep> {
    let Side { mut part, open } = side;
    k.check_cancelled(OP)?;
    // privately, as the cut that made the side: a turn is an edit (`p3::edit_brep`), and no
    // application is to see edits of a side that may still be declined
    // (a turn that failed leaves its face's seam where it was; the faces are the side's, not
    // the input's, so the shell's seam report has nowhere to name them)
    privately(k, |k| {
        seams_clear_of_loops(k, &mut part, &open, Clearance::Features)
    })?;
    as_it_came(k, |k| {
        isolated::private_cavity(k, &mut part, options, &open, false, LoopGaps::default())
    })
}

/// Whether face `f` of `b` stands square to the plane whose unit normal is `n`: a plane
/// containing `n`, or a cylinder whose axis runs along it.
fn square_to(b: &Brep, f: FaceId, n: Vec3) -> Result<bool> {
    if let Some(q) = plane(b, f)? {
        return Ok(q.normal.dot(n).abs() <= gamma(64));
    }
    Ok(match b.face(f)?.surface.as_ref().map(Surface::kind) {
        // a cylinder is a cone of no angle
        Some(SurfaceKind::Cone(c)) => {
            c.semi_angle_deg() == 0.0 && c.rev().position().z_axis().cross(n).length() <= EFF_ZERO
        }
        _ => false,
    })
}

/// Whether face `f` of `b` is a convex round that ends `wall` past `p` on a plane there: a
/// torus about `p`'s normal, its tube no wider than the wall, its tube's centre at or past
/// `p` and its far side `wall` past it, material inside the tube. Every point it cuts off
/// lies within the wall of it, so it changes nothing in the cavity.
fn far_round(k: &Kernel, b: &Brep, f: FaceId, p: Plane, wall: f64) -> Result<bool> {
    let Some(SurfaceKind::Torus(torus)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(false);
    };
    let tolerance = b.tolerance();
    let frame = torus.base.position;
    let (centre, axis) = (frame.origin(), frame.z_axis().unitize()?);
    let depth = p.normal.dot(centre - p.origin);
    if axis.cross(p.normal).length() > EFF_ZERO
        || depth < -tolerance
        || (depth + torus.minor_radius() - wall).abs() > tolerance
    {
        return Ok(false);
    }
    // convex: the face's normal leads away from the tube's centre circle. Read on a copy, as
    // a normal may build UV points, which the offset must not inherit where this declines
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let Some(outer) = face2::outer_faceuse(&probe, f)? else {
        return Ok(false);
    };
    let Some(&e) = face4::edges(&probe, f, None, false, None)?.first() else {
        return Ok(false);
    };
    let Some(v) = edge::start_vertex(&probe, e)? else {
        return Ok(false);
    };
    let at = probe.vertex(v)?.point;
    let outward = face_normal_at_vertex(k, &mut probe, v, f, outer)?.value;
    let radial = at - centre;
    let radial = (radial - axis * axis.dot(radial)).unitize()?;
    Ok(outward.dot(at - (centre + radial * torus.major_radius())) > 0.0)
}

/// The opening's plane where the open face is the floor of a recess exactly `wall` deep:
/// one open face with one loop, every face round it standing square to it and reaching past
/// its plane, the body reaching `wall` past that plane and no further, and each face that
/// reaches past it square to it, a plane facing as the opening does at that depth, or a
/// convex round ending on such a plane (`far_round`).
fn wall_deep_floor(k: &Kernel, b: &Brep, open: &[FaceId], wall: f64) -> Result<Option<Plane>> {
    let &[floor] = open else {
        return Ok(None);
    };
    if face2::loops(b, floor, false, None)?.len() != 1 {
        return Ok(None);
    }
    let Some(p) = opening_plane(k, b, open)? else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let mut beside: Vec<FaceId> = Vec::new();
    for e in face4::edges(b, floor, None, false, None)? {
        beside.extend(edge::faces(b, e, None)?.into_iter().filter(|&f| f != floor));
    }
    let mut deep = false;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if f == floor {
            continue;
        }
        let mut top = f64::NEG_INFINITY;
        let bounded = face_hull(k, b, f, &mut |q| {
            let (_, upper) = projection(q, p.origin, p.normal);
            top = top.max(upper);
            upper.is_finite()
        })?;
        if !bounded || top > wall + tolerance {
            return Ok(None);
        }
        let past = top > tolerance;
        if beside.contains(&f) && !(past && square_to(b, f, p.normal)?) {
            return Ok(None);
        }
        if !past || square_to(b, f, p.normal)? || far_round(k, b, f, p, wall)? {
            continue;
        }
        let Some(q) = plane(b, f)? else {
            return Ok(None);
        };
        let (lower, upper) = projection(q.origin, p.origin, p.normal);
        if q.normal.cross(p.normal).length() > gamma(64)
            || q.normal.dot(p.normal) < 0.0
            || lower < wall - tolerance
            || upper > wall + tolerance
        {
            return Ok(None);
        }
        deep = true;
    }
    Ok(deep.then_some(p))
}

/// Whether the part of `b` past `p` is one ring round the recess: the cut at `p` gives it one
/// face there, with an outline and the recess' rim. A second piece past the plane (a leg
/// beside the recess) is to keep its root, which opening the whole cut would take away.
fn one_ring_past(k: &mut Kernel, b: &Brep, p: Plane) -> Result<bool> {
    let Some(far) = side(k, b, p, true)? else {
        return Ok(false);
    };
    let &[cut] = far.open.as_slice() else {
        return Ok(false);
    };
    Ok(face2::loops(&far.part, cut, false, None)?.len() == 2)
}

/// The cavity of the inset shell of `source` whose one open face is the floor of a recess
/// exactly one wall deep (`wall_deep_floor`, `one_ring_past`). Everything past the floor's plane lies within
/// the wall of the faces at that depth, so it keeps no hollow, and the inset of the recess'
/// side faces has no height left. The cavity is that of the body cut at the plane, open on
/// the whole cut. `None` where `source` has no such floor, or the cut or its inset is not
/// made.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the attribute
/// stores.
pub(super) fn wall_deep_cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    let decided = match wall_deep_floor(k, source, open, wall) {
        Ok(decided) => decided,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(p) = decided else {
        return Ok(None);
    };
    if !one_ring_past(k, source, p)? {
        return Ok(None);
    }
    let Some(near) = side(k, source, p, false)? else {
        return Ok(None);
    };
    let Some(mut made) = declined(side_cavity(k, near, options))? else {
        return Ok(None);
    };
    made.refresh_cached_topology();
    if !is_manifold_solid(&made)? {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    isolated::adopt(made, caller).map(Some)
}

/// The cavity of the inset shell of `source` (`open` kept, `options` inward) where an
/// edge's inset passes the opening's plane: the source cut there, each side's cavity
/// made on its own and the two united, registered with `caller` as the offset's result
/// (module docs). `None` where it declines; `source` is then as it came.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the attribute
/// stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    // a query the decision cannot answer declines it, as a refused step below does
    let decided = match passes_opening(k, source, open, wall) {
        Ok(decided) => decided,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(p) = decided else {
        return Ok(None);
    };
    let Some(parts) = sides(k, source, p)? else {
        return Ok(None);
    };
    let mut united: Option<Brep> = None;
    for side in parts {
        let Some(mut made) = declined(side_cavity(k, side, options))? else {
            return Ok(None);
        };
        made.refresh_cached_topology();
        if !is_manifold_solid(&made)? {
            return Ok(None);
        }
        united = match united {
            None => Some(made),
            Some(first) => {
                let Some(both) = ignored(as_it_came(k, |k| {
                    privately(k, |k| boolean_union(k, first, made))
                }))?
                else {
                    return Ok(None);
                };
                Some(both)
            }
        };
    }
    let Some(mut united) = united else {
        return Ok(None);
    };
    united.refresh_cached_topology();
    if !is_manifold_solid(&united)? {
        return Ok(None);
    }
    // a face left on the opening's plane facing the body's side: the far side's cavity
    // ends there under material the body's side kept
    for f in bp1::faces(&united, None)? {
        k.check_cancelled(OP)?;
        if on_plane(&united, f, p, united.tolerance())? == Some(false) {
            return Ok(None);
        }
    }
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(united, caller).map(Some)
}
