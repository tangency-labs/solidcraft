//! Not upstream (solidcraft#41917): an inset shell's cavity that lost the wall round a hole
//! which runs across the opening's plane.
//!
//! Upstream: none (regularized inner offsets).
//!
//! **The event.** A hole runs along the opening's plane P and cuts through it, so the plane
//! face there is parted: the opening on one side of the hole, a piece that is not open (the
//! cap) on the other. Moved in by the wall, the hole's side can reach the inset of the body's
//! side, and the cap's inset shrinks to a point or to nothing. The cavity's corners there are
//! gone, and where the merge closes the cavity all the same, it does so with only a piece of
//! the hole's wall: a sound solid that comes right up to the hole.
//!
//! **How it is decided** ([`bores`]), before anything is offset. Every open face lies on P and
//! nothing of the body reaches past P; the faces of one hole's cylinder, its axis parallel to
//! P, have an edge with an open face and one with a closed face on P; every other edge
//! round them is convex or joins two of them (nothing stands in the hole or closes its end);
//! and no open face reaches past the hole's axis on the cap's side. That needs a closed face
//! on the plane of an open one, so nearly every shell is turned away by its face planes.
//!
//! **What is built** ([`cavity`]). The cavity is made as the ordinary offset makes it, but
//! apart from the caller's stores. Where it is nowhere nearer than the wall to the body's
//! outside ([`wall_kept`]), nothing is lost and the ordinary offset runs. Otherwise two pieces
//! are cut off at each such hole:
//! - the step: what lies past the axis on the cap's side, nearer to P than the wall. From
//!   each such point the way straight up leaves the body within the wall, through a face that
//!   is not open;
//! - the offset hole: what is nearer to the axis than the hole's radius and the wall, along
//!   the hole's length and a wall's more at each end. Its side carries the hole's attributes,
//!   as the offset's copy of its face.
//!
//! The step's own upright side lies within the offset hole, so it leaves no face.
//!
//! **Where it declines** (`None`: the ordinary offset stands, as it was). No hole is found;
//! the cavity is refused, or has the wall; a cut is refused, does not leave a solid, leaves the
//! offset hole still without a face, or leaves a face at an end of the cut, inside the body; or
//! the wall is still too thin somewhere.
//!
//! No recursion; the searches are bounded by the body's faces and edges, the cuts by its holes.

use super::cancel::privately;
use super::clip::{edge_hull, face_hull, projection};
use super::consumed::{plane, Plane};
use super::isolated;
use super::p2::ShellOptions;
use super::past_opening::{as_it_came, on_plane};
use super::patch_solid::inherit;
use super::step_gaps::LoopGaps;
use crate::boolean::api_brep::boolean_difference;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::thin_features::{oriented_cylinder, TANGENT_DEG};
use crate::offset::wall_room::wall_kept;
use crate::primitive::api_primitives::{create_box, create_cylinder_on};
use crate::query::api_queries::brep_bounding_box;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::{p1 as bp1, p5 as bp5};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::lost_bores";

/// A hole that parts the opening's plane (module docs, "How it is decided").
struct Bore {
    /// A point of the axis, and the axis's unit direction, along the opening's plane.
    origin: Point3,
    axis: Vec3,
    radius: f64,
    /// The unit direction along the opening's plane, across the axis, to the cap's side.
    across: Vec3,
    /// How far the hole's faces reach along the axis, from `origin`.
    reach: (f64, f64),
    /// The hole's faces.
    faces: Vec<FaceId>,
}

impl Bore {
    /// Whether the cylinder at `origin` along `axis` with `radius` is this hole's, grown by
    /// `wall`, within `tolerance`.
    fn is_side(
        &self,
        (origin, axis, radius): (Point3, Vec3, f64),
        wall: f64,
        tolerance: f64,
    ) -> bool {
        self.axis.cross(axis).length() <= gamma(64)
            && (origin - self.origin).cross(self.axis).length() <= tolerance
            && (self.radius + wall - radius).abs() <= tolerance
    }
}

/// Face `f`'s cylinder where the material lies outside it, as a hole's side.
fn hole_cylinder(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3, f64)>> {
    Ok(oriented_cylinder(k, b, f)?.and_then(|(o, a, r, inside)| (!inside).then_some((o, a, r))))
}

/// Calls `visit` with points whose hull reaches as far in every direction as face `f` does. A
/// plane, cylinder or cone is as far out at its edges as anywhere, since it is flat along a
/// line through each of its points, so there the edges' hulls do; `false` where a hull is
/// missing or `visit` stops.
fn extent(k: &Kernel, b: &Brep, f: FaceId, visit: &mut impl FnMut(Point3) -> bool) -> Result<bool> {
    let ruled = matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_) | SurfaceKind::Cone(_))
    );
    if !ruled {
        return face_hull(k, b, f, visit);
    }
    let edges = face4::edges(b, f, None, false, None)?;
    let mut bounded = !edges.is_empty();
    for e in edges {
        bounded = bounded && edge_hull(k, b, e, visit)?;
    }
    Ok(bounded)
}

/// The opening's plane and the faces that lie on it, facing as it does, but are not open:
/// `None` where an open face lies on another plane, there is no such face, or the body
/// reaches past the plane.
fn parted_plane(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Option<(Plane, Vec<FaceId>)>> {
    let Some(p) = open.first().map(|&f| plane(b, f)).transpose()?.flatten() else {
        return Ok(None);
    };
    let faces = bp1::faces(b, None)?;
    let mut caps = Vec::new();
    for &f in &faces {
        k.check_cancelled(OP)?;
        let lies = on_plane(b, f, p, b.tolerance())? == Some(true);
        if open.contains(&f) {
            if !lies {
                return Ok(None);
            }
        } else if lies {
            caps.push(f);
        }
    }
    if caps.is_empty() {
        return Ok(None);
    }
    for f in faces {
        k.check_cancelled(OP)?;
        if !extent(k, b, f, &mut |q| {
            projection(q, p.origin, p.normal).1 <= b.tolerance()
        })? {
            return Ok(None);
        }
    }
    Ok(Some((p, caps)))
}

/// Which side of the hole's axis the cap lies on, where the faces of `bore` part the plane
/// `p` between a face of `open` and one of `caps`, and every other edge round them is convex
/// or joins two of them.
fn cap_side(
    k: &Kernel,
    b: &mut Brep,
    bore: &Bore,
    open: &[FaceId],
    caps: &[FaceId],
) -> Result<Option<Vec3>> {
    let (mut opening, mut cap) = (None, None);
    for &f in &bore.faces {
        for e in face4::edges(b, f, None, false, None)? {
            k.check_cancelled(OP)?;
            let Some(g) = edge::faces(b, e, None)?
                .into_iter()
                .find(|g| !bore.faces.contains(g))
            else {
                continue;
            };
            let side = if open.contains(&g) {
                &mut opening
            } else if caps.contains(&g) {
                &mut cap
            } else {
                let own = face2::outer_faceuse(b, f)?;
                let mut used = None;
                for u in edge::edgeuses(b, e, None, None)? {
                    if own.is_some() && eu1::faceuse(b, u)? == own {
                        used = Some(u);
                    }
                }
                let Some(used) = used else {
                    return Ok(None);
                };
                if !eu2::is_convex_radial_sector(k, b, used, 5, false, TANGENT_DEG)? {
                    return Ok(None);
                }
                continue;
            };
            let Some(v) = edge::start_vertex(b, e)? else {
                return Ok(None);
            };
            let to = (b.vertex(v)?.point - bore.origin).dot(bore.across);
            // the two rims of the hole on the plane lie at one distance on either side
            if side
                .replace(to)
                .is_some_and(|was| was.is_sign_positive() != to.is_sign_positive())
            {
                return Ok(None);
            }
        }
    }
    let (Some(opening), Some(cap)) = (opening, cap) else {
        return Ok(None);
    };
    let across = if cap > 0.0 { bore.across } else { -bore.across };
    Ok((opening * cap < 0.0).then_some(across))
}

/// The holes of `b` that part the opening's plane (module docs, "How it is decided"), and
/// that plane.
fn bores(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Option<(Plane, Vec<Bore>)>> {
    let Some((p, caps)) = parted_plane(k, b, open)? else {
        return Ok(None);
    };
    let mut found: Vec<Bore> = Vec::new();
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let Some((origin, axis, radius)) = hole_cylinder(k, b, f)? else {
            continue;
        };
        if axis.dot(p.normal).abs() > gamma(64) {
            continue;
        }
        let known = found
            .iter()
            .position(|c| c.is_side((origin, axis, radius), 0.0, b.tolerance()));
        let at = known.unwrap_or(found.len());
        if known.is_none() {
            found.push(Bore {
                origin,
                axis,
                radius,
                across: p.normal.cross(axis).unitize()?,
                reach: (f64::INFINITY, f64::NEG_INFINITY),
                faces: Vec::new(),
            });
        }
        let Some(bore) = found.get_mut(at) else {
            continue;
        };
        let (origin, axis) = (bore.origin, bore.axis);
        let reach = &mut bore.reach;
        if !extent(k, b, f, &mut |q| {
            let (lower, upper) = projection(q, origin, axis);
            *reach = (reach.0.min(lower), reach.1.max(upper));
            lower.is_finite() && upper.is_finite()
        })? {
            return Ok(None);
        }
        bore.faces.push(f);
    }
    // reading an edge's sector may build trims, which the ordinary offset must not inherit
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let mut parting = Vec::new();
    for mut bore in found {
        let Some(across) = cap_side(k, &mut probe, &bore, open, &caps)? else {
            continue;
        };
        bore.across = across;
        let mut clear = true;
        for &f in open {
            clear &= extent(k, b, f, &mut |q| {
                projection(q, bore.origin, across).1 <= 0.0
            })?;
        }
        if clear {
            parting.push(bore);
        }
    }
    Ok((!parting.is_empty()).then_some((p, parting)))
}

/// Whether `cavity` has a face on the side of `bore` grown by `wall`.
fn has_side(k: &Kernel, cavity: &Brep, bore: &Bore, wall: f64) -> Result<bool> {
    for f in bp1::faces(cavity, None)? {
        if let Some(side) = hole_cylinder(k, cavity, f)? {
            if bore.is_side(side, wall, cavity.tolerance()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `cavity` less `cutter`, a solid still; `None` where it leaves none.
fn less(k: &mut Kernel, cavity: Brep, cutter: Brep) -> Result<Option<Brep>> {
    let mut left = as_it_came(k, |k| {
        privately(k, |k| boolean_difference(k, cavity, cutter))
    })?;
    left.refresh_cached_topology();
    Ok(is_manifold_solid(&left)?.then_some(left))
}

/// The step (module docs, "What is built") cut from `cavity`, which is handed back as it is
/// where none of its edges reaches into the step.
fn cut_step(
    k: &mut Kernel,
    cavity: Brep,
    bore: &Bore,
    p: Plane,
    wall: f64,
    size: f64,
) -> Result<Option<Brep>> {
    let tolerance = cavity.tolerance();
    let mut reaches = false;
    for e in bp1::edges(&cavity, None)? {
        let bounded = edge_hull(k, &cavity, e, &mut |q| {
            reaches |= projection(q, p.origin, p.normal).1 > tolerance - wall
                && projection(q, bore.origin, bore.across).1 > tolerance;
            true
        })?;
        reaches |= !bounded;
    }
    if !reaches {
        return Ok(Some(cavity));
    }
    let mut cutter = create_box(
        k,
        Point3::new(-size, 0.0, -wall),
        2.0 * size,
        size,
        2.0 * wall,
    )?;
    let foot = bore.origin - p.normal * p.normal.dot(bore.origin - p.origin);
    let frame = Axis2Placement::from_stored(foot, bore.across.cross(p.normal), bore.across);
    bp5::transform(k, &mut cutter, &frame, None, false)?;
    less(k, cavity, cutter)
}

/// The offset hole (module docs, "What is built") cut from `cavity`; `None` too where it
/// leaves no side, or a face at one of its ends. `up` is the opening's normal, square to the
/// hole's axis.
fn cut_bore(
    k: &mut Kernel,
    source: &Brep,
    cavity: Brep,
    bore: &Bore,
    up: Vec3,
    wall: f64,
) -> Result<Option<Brep>> {
    let (from, to) = (bore.reach.0 - wall, bore.reach.1 + wall);
    let foot = bore.origin + bore.axis * from;
    // the seam runs along the top of the cutter, over the opening's plane, clear of the cavity
    let frame = Axis2Placement::from_stored(foot, up, bore.axis.cross(up));
    let mut cutter = create_cylinder_on(k, &frame, bore.radius + wall, to - from)?;
    for f in bp1::faces(&cutter, None)? {
        if oriented_cylinder(k, &cutter, f)?.is_none() {
            continue;
        }
        let side = EntityRef::Face(f);
        if let Some(&own) = bore.faces.first() {
            inherit(source, EntityRef::Face(own), &mut cutter, side)?;
        }
        cutter.add_attribute(
            side,
            Attribute::long(ids::OFFSET_ROLE, ids::OFFSET_ROLE_COPY, Behavior::Copy),
        )?;
    }
    let Some(left) = less(k, cavity, cutter)? else {
        return Ok(None);
    };
    let tolerance = left.tolerance();
    for f in bp1::faces(&left, None)? {
        for (end, normal) in [(from, bore.axis), (to, -bore.axis)] {
            let end = Plane {
                origin: bore.origin + bore.axis * end,
                normal,
            };
            if on_plane(&left, f, end, tolerance)? == Some(true) {
                return Ok(None);
            }
        }
    }
    Ok(has_side(k, &left, bore, wall)?.then_some(left))
}

/// The private cavity of the inset shell of `source` (`open` kept, `options` inward) with the
/// walls it lost round holes that part the opening's plane put back (module docs); `None`
/// where it lost none, or one of them is not put back.
///
/// # Errors
///
/// A cancellation of any call made.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    recharted_shell_triangles: bool,
    gaps: LoopGaps,
) -> Result<Option<Brep>> {
    match put_back(k, source, open, options, recharted_shell_triangles, gaps) {
        // what one step cannot answer, the ordinary offset is asked
        Err(e) if !e.is_cancelled() => Ok(None),
        made => made,
    }
}

/// Whether `made`, a cavity of `source` (`open` kept) that another step made, is nowhere nearer
/// than `wall` to the outside where a hole parts the opening's plane; `true` where none does, and
/// `false` where it cannot be told.
///
/// # Errors
///
/// A cancellation of any call made.
pub(super) fn walls_kept(
    k: &mut Kernel,
    source: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    let kept = match bores(k, source, open) {
        Ok(None) => Ok(true),
        Ok(Some(_)) => wall_kept(k, source, made, open, wall),
        Err(e) => Err(e),
    };
    match kept {
        Err(e) if !e.is_cancelled() => Ok(false),
        kept => kept,
    }
}

/// [`cavity`], with the refusal of any step its own.
fn put_back(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    recharted_shell_triangles: bool,
    gaps: LoopGaps,
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    let Some((p, bores)) = bores(k, source, open)? else {
        return Ok(None);
    };
    let mut apart = source.clone_standing_for_self_keeping_definitions()?;
    let mut made = as_it_came(k, |k| {
        let triangles = recharted_shell_triangles;
        isolated::private_cavity(k, &mut apart, options, open, triangles, gaps, &[])
    })?;
    made.refresh_cached_topology();
    if !is_manifold_solid(&made)? {
        return Ok(None);
    }
    if wall_kept(k, source, &made, open, wall)? {
        return Ok(None);
    }
    let size = brep_bounding_box(k, source, false)?;
    let size = (size.max() - size.min()).length() + wall;
    for bore in &bores {
        k.check_cancelled(OP)?;
        let Some(stepped) = cut_step(k, made, bore, p, wall, size)? else {
            return Ok(None);
        };
        made = stepped;
    }
    for bore in &bores {
        k.check_cancelled(OP)?;
        let Some(cut) = cut_bore(k, source, made, bore, p.normal, wall)? else {
            return Ok(None);
        };
        made = cut;
    }
    Ok(wall_kept(k, source, &made, open, wall)?.then_some(made))
}
