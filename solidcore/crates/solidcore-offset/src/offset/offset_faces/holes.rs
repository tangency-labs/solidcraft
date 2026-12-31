//! (not in the fork, #24675) Plain holes opening on a moved plane, filled before the move and
//! drilled again after it.
//!
//! A hole drilled into a moved plane, or into the round on its rim, follows the plane when
//! the faces around it can be extended to meet the plane's new place: its wall runs on up to
//! it. Where a narrowing side passes through the hole on the way (a cone's top raised until
//! the cone's wall reaches inside the hole), the hole's rim and the plane's outer rim cross,
//! which the local operation cannot build. The part as modelled, the move made before the
//! hole was drilled, is then the body with the hole filled, moved with its rounds following,
//! and drilled again along the same wall from the same floor up past the plane's new place.
//!
//! Only after the move refuses, and only for a plain hole: one cylinder wall (its seam may cut
//! it into pieces) about an axis along the plane's normal, and one flat floor facing out
//! along that normal below the plane, the floor bounded only by the wall and the wall only
//! by the floor and the faces the hole opens on (the moved plane and the rounds on it). Neither the
//! wall nor the floor is itself moved: such a hole drilled again would stand where it was. Any
//! failure on the way leaves the move's first refusal standing.

use super::{
    face_across, face_edges, marked_moved, FollowedBlendMark, OffsetFacesExecutive,
    OffsetFacesRefusal, MARK_MOVED, TANGENCY_TOL_DEG,
};
use crate::blend::feature_executive::{defeature_and_rebuild, remove_patch_rims, RebuildBrepType};
use crate::boolean::api_brep::boolean_difference;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::offset::offset_executive::consumed;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::recognise::analytic_of;
use crate::topology::{edge, Brep, FaceId};

/// A plain hole, as found before it is filled: its faces, and the cylinder that drills it
/// again (its wall's own placement moved onto the floor, its axis turned out of the body).
pub(super) struct Hole {
    /// Its wall's pieces and its floor.
    pub(super) faces: Vec<FaceId>,
    /// The drill's frame: its origin the axis's foot on the floor, its z axis along the
    /// moved plane's outward normal, its x axis the wall's (so the seams agree).
    pub(super) frame: Axis2Placement,
    /// The wall's radius.
    pub(super) radius: f64,
    /// The floor's depth below the plane, along its normal.
    pub(super) depth: f64,
}

/// A cylinder: a point of its axis, its unit axis, its radius, and the x axis of its own
/// frame where it has one (so a drill along it starts its seam where the wall does).
#[derive(Clone, Copy)]
pub(super) struct Cylinder {
    pub(super) origin: Vec3,
    pub(super) axis: Vec3,
    pub(super) radius: f64,
    pub(super) x_axis: Option<Vec3>,
}

impl Cylinder {
    /// Its radius.
    pub(super) fn radius(&self) -> f64 {
        self.radius
    }

    /// How far along the axis `p` is from the origin.
    pub(super) fn along(&self, p: Vec3) -> f64 {
        (p - self.origin).dot(self.axis)
    }

    /// How far `p` is from the axis.
    pub(super) fn off_axis(&self, p: Vec3) -> f64 {
        let off = p - self.origin;
        (off - self.axis * off.dot(self.axis)).length()
    }

    /// Whether a plane with the unit normal `normal` is square to the axis.
    pub(super) fn is_square_to(&self, normal: Vec3) -> bool {
        parallel(self.axis, normal)
    }

    /// Whether `other` is the same cylinder, whichever way its axis points.
    pub(super) fn is_the_same(&self, other: &Self, tol: f64) -> bool {
        self.is_square_to(other.axis)
            && self.off_axis(other.origin) <= tol
            && (self.radius - other.radius).abs() <= tol
    }

    /// The frame of a drill that starts `along` the axis from the origin, its x axis the wall's
    /// own where it has one.
    pub(super) fn frame_at(&self, along: f64) -> Option<Axis2Placement> {
        let axis = self.axis;
        let x = match self.x_axis {
            Some(x) => x,
            None if axis.x.abs() < 0.9 => axis.normal_in_plane(Vec3::new(1.0, 0.0, 0.0)),
            None => axis.normal_in_plane(Vec3::new(0.0, 1.0, 0.0)),
        };
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(self.origin + axis * along, x, axis.cross(x))
            .ok()?;
        Some(frame)
    }
}

/// The cylinder face `f` lies on, exactly ([`analytic_of`]: its own surface, or a NURBS or
/// sweep proved to be one, as an extruded circle is), or `None` for a face on another
/// surface.
pub(super) fn cylinder_of(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Cylinder>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(found) = analytic_of(k, surface, tol)? else {
        return Ok(None);
    };
    if !found.exact {
        return Ok(None);
    }
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = found.implicit
    else {
        return Ok(None);
    };
    if tan_angle != 0.0 {
        return Ok(None);
    }
    let x_axis = match found.support {
        Some(AnalyticSupport::Cylinder { placement, .. }) => Some(placement.x_axis()),
        _ => None,
    };
    Ok(Some(Cylinder {
        origin,
        axis,
        radius,
        x_axis,
    }))
}

/// Whether the unit vectors `a` and `b` are parallel or opposite within
/// [`TANGENCY_TOL_DEG`].
fn parallel(a: Vec3, b: Vec3) -> bool {
    let limit = det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
    let cos = a.dot(b).abs();
    !cos.is_nan() && cos >= limit
}

/// Whether `p` and `q` are one cylinder: parallel axes, each origin within `tol` of the
/// other's axis, and radii within `tol`.
pub(super) fn same_cylinder(p: &Cylinder, q: &Cylinder, tol: f64) -> bool {
    if !parallel(p.axis, q.axis) || (p.radius - q.radius).abs() > tol {
        return false;
    }
    let off = q.origin - p.origin;
    let across = off - p.axis * off.dot(p.axis);
    across.length() <= tol
}

/// The faces a hole may open on beside `moved`: the moved face and the faces across its
/// manifold tangent edges (its rounds).
fn mouth_of(k: &Kernel, b: &mut Brep, moved: FaceId) -> Result<Vec<FaceId>> {
    let mut mouth = vec![moved];
    for e in face_edges(b, moved)? {
        if !edge::is_manifold(b, e)? || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            continue;
        }
        if let Some(f) = face_across(b, e, moved)? {
            if !mouth.contains(&f) {
                mouth.push(f);
            }
        }
    }
    Ok(mouth)
}

/// The plain hole whose wall holds `start`, opening on the faces `mouth` of the moved plane
/// `plane`, or `None` for anything else (a boss, a groove, a pocket of another shape, a hole
/// across the plane or not along its normal).
fn hole_from(
    k: &Kernel,
    b: &Brep,
    start: FaceId,
    mouth: &[FaceId],
    plane: consumed::Plane,
    tol: f64,
) -> Result<Option<Hole>> {
    let Some(cylinder) = cylinder_of(k, b, start, tol)? else {
        return Ok(None);
    };
    if !parallel(cylinder.axis, plane.normal) {
        return Ok(None);
    }
    let mut wall = vec![start];
    let mut floor: Option<(FaceId, consumed::Plane)> = None;
    let mut ii = 0usize;
    while let Some(&f) = wall.get(ii) {
        ii += 1;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                // an edge that is not manifold, or the wall's own seam
                if edge::faces(b, e, None)?.iter().all(|&x| x == f) {
                    continue;
                }
                return Ok(None);
            };
            if wall.contains(&g) || mouth.contains(&g) {
                continue;
            }
            if let Some(other) = cylinder_of(k, b, g, tol)? {
                if same_cylinder(&cylinder, &other, tol) {
                    wall.push(g);
                    continue;
                }
                return Ok(None);
            }
            match (floor, consumed::plane(b, g)?) {
                (Some((had, _)), _) if had == g => {}
                (None, Some(p))
                    if p.normal.dot(plane.normal)
                        >= det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0)) =>
                {
                    floor = Some((g, p));
                }
                _ => {
                    return Ok(None);
                }
            }
        }
    }
    let Some((floor, floor_plane)) = floor else {
        return Ok(None);
    };
    // the floor bounded by the wall alone
    for e in face_edges(b, floor)? {
        match face_across(b, e, floor)? {
            Some(g) if wall.contains(&g) => {}
            _ => return Ok(None),
        }
    }
    let depth = plane.normal.dot(plane.origin - floor_plane.origin);
    if depth.is_nan() || depth <= tol {
        return Ok(None);
    }
    // the drill's frame: its origin the axis's foot on the floor, its z axis the plane's
    // outward normal, its x axis the wall's own where it has one
    let along = cylinder.axis.dot(plane.normal);
    let axis = if along < 0.0 {
        cylinder.axis * -1.0
    } else {
        cylinder.axis
    };
    let origin = cylinder.origin
        + axis * (plane.normal.dot(floor_plane.origin - cylinder.origin) / along.abs());
    let x = match cylinder.x_axis {
        Some(x) => x,
        None if axis.x.abs() < 0.9 => axis.normal_in_plane(Vec3::new(1.0, 0.0, 0.0)),
        None => axis.normal_in_plane(Vec3::new(0.0, 1.0, 0.0)),
    };
    let mut frame = Axis2Placement::default();
    if frame.set_canonical(origin, x, axis.cross(x)).is_err() {
        return Ok(None);
    }
    let mut faces = wall;
    faces.push(floor);
    Ok(Some(Hole {
        faces,
        frame,
        radius: cylinder.radius,
        depth,
    }))
}

impl OffsetFacesExecutive {
    /// (not in the fork, #24675) The plain holes opening on the moved planes `moved` or on
    /// their rounds, each once; none whose own wall or floor is moved.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn plain_holes(
        k: &Kernel,
        b: &mut Brep,
        moved: &[FaceId],
        tol: f64,
    ) -> Result<Vec<Hole>> {
        let mut holes: Vec<Hole> = Vec::new();
        for &f in moved {
            let Some(plane) = consumed::plane(b, f)? else {
                continue;
            };
            let mouth = mouth_of(k, b, f)?;
            for &m in &mouth {
                for e in face_edges(b, m)? {
                    let Some(g) = face_across(b, e, m)? else {
                        continue;
                    };
                    if mouth.contains(&g) || holes.iter().any(|h| h.faces.contains(&g)) {
                        continue;
                    }
                    // (a hole whose wall or floor moves too is not drilled again as it was)
                    if let Some(hole) = hole_from(k, b, g, &mouth, plane, tol)?
                        .filter(|hole| !hole.faces.iter().any(|x| moved.contains(x)))
                    {
                        holes.push(hole);
                    }
                }
            }
        }
        Ok(holes)
    }

    /// (not in the fork, #24675) Gives each planar cap of a filled hole the exact plane of the
    /// moved face whose mouth it fills: a face of `supports` that is marked moved, lies across one
    /// of the cap's edges, and whose plane the cap's own lies on within `tol`. The mouth's edges
    /// already bounded that face, so they lie on its plane. The cap's own plane is fitted through
    /// the mouth. Where the mouth's curves are not exact (a wall cut through a round that was
    /// taken off), that fit tilts away from the face by more than the join between them allows.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the surface's replacement.
    fn lay_caps_on_moved_planes(
        k: &mut Kernel,
        b: &mut Brep,
        caps: &[FaceId],
        supports: &[FaceId],
        tol: f64,
    ) -> Result<()> {
        let cos_tol = det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
        for &c in caps {
            let Some(cap) = consumed::plane(b, c)? else {
                continue;
            };
            let mut host = None;
            for e in face_edges(b, c)? {
                let Some(g) = face_across(b, e, c)? else {
                    continue;
                };
                if !supports.contains(&g)
                    || !FollowedBlendMark::has(b, Some(EntityRef::Face(g)), MARK_MOVED)
                {
                    continue;
                }
                let Some(plane) = consumed::plane(b, g)? else {
                    continue;
                };
                if cap.normal.dot(plane.normal) >= cos_tol
                    && (cap.origin - plane.origin).dot(plane.normal).abs() <= tol
                {
                    host = Some(g);
                    break;
                }
            }
            let Some(g) = host else {
                continue;
            };
            let Some(surface) = b.face(g)?.surface.clone() else {
                continue;
            };
            crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
                let face_ref = (env.key_of)(EntityRef::Face(c));
                crate::topology::brep::p2::replace_surface(
                    k,
                    b,
                    env,
                    c,
                    surface,
                    face_ref,
                    crate::topology::brep::p2::OldSurface::Delete,
                    true,
                )
                .map(drop)
            })?;
        }
        Ok(())
    }

    /// (not in the fork, #24675) The move by `distance` of the faces marked moved, made with
    /// their plain holes filled ([`Self::plain_holes`]): the blends that follow the faces taken
    /// off first (so a hole that cut a round opens on the plane alone), each hole taken off,
    /// its mouth capped with the plane and the cap run into it; the faces moved and the
    /// blends put back; and each hole drilled again from its floor up past the plane's new
    /// place.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for no plain hole, one that does not
    /// come off, whose cap does not run into the moved face or that leaves no closed solid, a
    /// hole the move closes, or a drill that does not cut; the refusals and errors of the move.
    pub(super) fn move_without_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
    ) -> Result<()> {
        // 1 to 3 of the move: the blends that follow, kept and taken off
        let moved = marked_moved(b)?;
        let mut blends = self.collect(k, b, &moved, tol)?;
        self.keep_and_mark(b, &mut blends)?;
        self.take_off(k, b, &mut blends)?;

        let mut drills: Vec<(Axis2Placement, f64, f64)> = Vec::new();
        // each hole found again once the one before is filled: filling can renumber faces
        let count = Self::plain_holes(k, b, &marked_moved(b)?, tol)?.len();
        for _ in 0..count {
            let holes = Self::plain_holes(k, b, &marked_moved(b)?, tol)?;
            let Some(hole) = holes.into_iter().next() else {
                break;
            };
            let before = crate::topology::brep::p1::faces(b, None)?;
            match defeature_and_rebuild(
                k,
                b,
                &hole.faces,
                RebuildBrepType::PlanarCap,
                RebuildBrepType::None,
            ) {
                Ok(_) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a hole in a moved face could not be filled",
                        None,
                        Some(e),
                    ));
                }
            }
            b.refresh_cached_topology();
            // the plane run on across the hole's mouth: the cap's rim taken out
            let (caps, supports): (Vec<FaceId>, Vec<FaceId>) =
                crate::topology::brep::p1::faces(b, None)?
                    .into_iter()
                    .partition(|f| !before.contains(f) || hole.faces.contains(f));
            Self::lay_caps_on_moved_planes(k, b, &caps, &supports, tol)?;
            remove_patch_rims(k, b, &supports, &caps)?;
            b.refresh_cached_topology();
            for f in crate::topology::brep::p1::faces(b, None)? {
                if caps.contains(&f)
                    && !FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED)
                {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a hole in a moved face, filled, left its mouth apart from the face",
                        None,
                    ));
                }
            }
            if !crate::topology::brep::p2::is_manifold_solid(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a hole in a moved face, filled, left no closed solid",
                    None,
                ));
            }
            // from the floor to the plane moved by `distance`, and on by the hole's radius,
            // so the drill's end is clear of the plane
            let reach = hole.depth + distance;
            if reach.is_nan() || reach <= tol {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a hole in a moved face would close under the face's new place",
                    None,
                ));
            }
            drills.push((hole.frame, hole.radius, reach + hole.radius));
        }
        if drills.is_empty() {
            return Err(self.refuse(
                OffsetFacesRefusal::Unsupported,
                "no plain hole in a moved face to fill",
                None,
            ));
        }

        // 4 to 6: the faces moved, the blends put back
        self.move_faces(k, b, distance, tol)?;
        if !blends.is_empty() {
            self.reblend(k, b, &blends)?;
            Self::restore(k, b, &blends)?;
        }
        FollowedBlendMark::remove_from_topology(b)?;

        for (frame, radius, height) in drills {
            let drill = create_cylinder_on(k, &frame, radius, height)?;
            let body = std::mem::take(b);
            *b = match boolean_difference(k, body, drill) {
                Ok(cut) => cut,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a hole in a moved face could not be drilled again",
                        None,
                        Some(e),
                    ));
                }
            };
            b.refresh_cached_topology();
            if !crate::topology::brep::p2::is_manifold_solid(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a hole in a moved face, drilled again, left no closed solid",
                    None,
                ));
            }
        }
        Ok(())
    }
}
