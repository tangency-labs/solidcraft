//! Not upstream: removing a ring fillet (a round all the way round a boss's foot or rim)
//! and closing the hole with the sharp edge where its two tangent faces meet.
//!
//! Port of the SolidCraft fork's `SmRingFilletRemoval` (tangency-labs/smlib 52bfef0,
//! `SmFilletRemoval.cpp` / `.h`, and `SmBrep::JoinShellsAtVertex`, `SmBrep.cpp`), as
//! amended by 661f79c. WR-605; used by [`super::delete_fillet_face`] for every ring
//! fillet (formerly only with `Kernel::fixes.fillet_removal_takes_ring_fillets`).
//!
//! | Rust                                    | Fork                                           |
//! |-----------------------------------------|------------------------------------------------|
//! | [`RingFilletRemoval`]                   | `SmRingFilletRemoval`                          |
//! | [`RingFilletRemoval::new`]              | `SmRingFilletRemoval::SmRingFilletRemoval`     |
//! | [`RingFilletRemoval::is_ring`]          | `SmRingFilletRemoval::IsRing`                  |
//! | [`RingFilletRemoval::remove_face`]      | `SmRingFilletRemoval::RemoveFace`              |
//! | `collect_ring_topology` (private)       | `SmRingFilletRemoval::CollectRingTopology`     |
//! | `intersect_tangent_surfaces` (private)  | `SmRingFilletRemoval::IntersectTangentSurfaces`|
//! | `find_side_edge_extension` (private)    | `SmRingFilletRemoval::FindSideEdgeExtension`   |
//! | `do_removal` (private)                  | `SmRingFilletRemoval::DoRemoval`               |
//! | [`join_shells_at_vertex`]               | `SmBrep::JoinShellsAtVertex`                   |
//!
//! Deviations:
//! - **661f79c.** The glue joins the shells of every region (WR-607), and `DoRemoval`
//!   neither calls `JoinShellsAtVertex` nor clips the tangent faces' domains to their
//!   surfaces', as the fork after 661f79c (not as 52bfef0).
//! - **Ownership.** The new curves are owned values moved into the B-rep (upstream's
//!   pointers, cleared once the B-rep has them). Each B-rep edit notifies through the
//!   kernel's callbacks (`with_kernel_callbacks`). As the fork, a new curve's owner is set
//!   after `SetCurve`, which records the edit's identity of the edge: a B-rep its caller
//!   names ([`NamingScheme::Caller`](crate::topology::NamingScheme::Caller)) owns the
//!   edge's geometry by it from then on.
//! - **Null pointers.** Where the fork dereferences `NULL` the port names what is
//!   missing as the parent module does: an edge's curve, a face's surface, an edge's
//!   vertex, a link of the topology it walks (a rail without primary edge use, a shell
//!   without region), or an object the removal holds as a defect, each keeping
//!   `SM_ERR_NULL_POINTER`.
//! - **Domains before trims.** `DoRemoval` grows each tangent face's UV domain to take in
//!   the sharp edge before it makes the edge's UV trims there, as the chain removal opens
//!   its supports (`support_domain`, `include_trim`). The fork makes the trims first, and a
//!   trim is made within its face's domain: on a face whose domain stops at the rail the
//!   trim stays at the rail, and the edge's tolerance is widened to twice the gap between
//!   them. The sharp edge is proved to lie on both surfaces before the edit, and after its
//!   trims it is no wider than the tolerance or the rail it took over.
//! - **Consumed shoulder.** An inner torus between concentric cylinders has no
//!   sharp edge where its supports intersect. Its complete outer rim instead
//!   fixes a planar shoulder, and its smaller cylinder continues to that plane.
//! - No recursion.

use super::{
    bspline_part, bspline_part_with_nurb, curve_without_net, defect, edge_curve, edge_vertex,
    editing_disabled, face_surface, glue_edges, have, null, own, own_edge_curve, refused,
    set_vertex_point, stopped, OP, TANGENCY_TOL_DEG,
};
use crate::blend::blend_corner::end::circle_of;
use crate::blend::fillet_section::interval::{box3, Ivl};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, RemovalInput, RemovalRefusal as R, RemovalStop};
use crate::error::{ignore_status, EntityRef, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::context::Context;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::NotifyOperation;
use crate::geom::solution_array::SolutionType;
use crate::geom::vector2d::{Point2, Vec2};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_DEG, PI};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cone::Cone;
use crate::surface::extend::Continuity;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::plane::Plane;
use crate::surface::recognise::torus_of;
use crate::surface::side::BoxSide;
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::{self as brep_p2, NotifyArg};
use crate::topology::brep::p3::{self as brep_p3, with_kernel_callbacks, DeleteFaceOptions};
use crate::topology::edge::{self, SetCurveOptions};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p1::UvTrimCurveArg;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::edgeuse::p3::{get_or_create_uv_trim_curve, normalized_evaluate_read_only};
use crate::topology::topology_traverser::Marks;
use crate::topology::{shell, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// The removal of one ring fillet face (`SmRingFilletRemoval`, not upstream).
///
/// A ring fillet has no ends: its two rails are closed edges, each with one vertex, and
/// its surface's seam (if it has one) is an edge from one rail's vertex to the other's.
/// The face's edges are two closed tangent manifold edges and at most one seam edge
/// joining the rails' vertices; each rail's other face (a tangent face) has a surface
/// derived from `SmBSplineSurface`, and the two tangent faces differ; at each rail's
/// vertex the only other edges are the fillet's seam and at most one seam of the tangent
/// face (a cylinder's seam line).
///
/// The sharp edge is the surface/surface intersection of the two tangent faces'
/// surfaces, the closed curve nearest to the rails. The search uses their natural
/// domains and opens planar and cylindrical chamfer supports to their section.
/// A seam that ends before the sharp edge is continued along its line or, for a circular
/// isoparametric seam, along the supporting surface within its natural domain. The
/// sharp edge and the seam continuations are planned before the B-rep changes. With
/// opened supports, the sharp edge's new trims are certified before the edit commits.
#[derive(Debug, Clone)]
pub struct RingFilletRemoval {
    /// `m_pFaceToDelete`.
    face_to_delete: Option<FaceId>,
    /// `m_d3dTol`.
    tol_3d: f64,
    /// `m_aRails`: the closed tangent edges.
    rails: [Option<EdgeId>; 2],
    /// `m_aTanFaces`: the face across each rail.
    tan_faces: [Option<FaceId>; 2],
    /// `m_aVertices`: each rail's vertex.
    vertices: [Option<VertexId>; 2],
    /// `m_pSeam`: the fillet's seam.
    seam: Option<EdgeId>,
    /// `m_aSideEdges`: the tangent face's seam at each rail's vertex.
    side_edges: [Option<EdgeId>; 2],
    /// `m_aSideAtHigh`: the side edge's high end is at the rail's vertex.
    side_at_high: [bool; 2],
    /// `m_aSideParams`: where each side edge reaches the new vertex, on its curve.
    side_params: [f64; 2],
    /// `m_aSideCurves`: a side edge's curve continued to the new vertex (`None`: its
    /// curve reaches it).
    side_curves: [Option<Curve>; 2],
    /// `m_aSideUVs[side][k]`: the side edge's UV trims run on to the new vertex.
    side_uvs: [[Option<Curve>; 2]; 2],
    /// `m_aSideUVOwners[side][k]`: the edge uses that own them.
    side_uv_owners: [[Option<EdgeuseId>; 2]; 2],
    /// `m_sNewVertex`: the sharp edge's vertex.
    new_vertex: Point3,
    /// `m_pNewEdgeCurve`: the sharp edge, starting and ending at the new vertex, running
    /// as rail 0.
    new_edge_curve: Option<Curve>,
    /// Not upstream: the UV domain of each tangent face's surface that takes in the sharp edge.
    tan_domains: [Option<Extent2d>; 2],
    /// A continued cylinder to install with its existing UV parameters.
    continued_cylinder: Option<(FaceId, Box<Surface>)>,
    /// A plane and cylinder whose search windows had to be opened for the sharp circle.
    opened_chamfer_supports: bool,
    /// `m_bNotExact`.
    not_exact: bool,
    /// Not upstream: the rails the removal takes ([`RingRails`]).
    kind: RingRails,
    /// Not upstream: a chamfer's axis and its apex `(r, z)` about it.
    axis: Option<Axis>,
    apex: Option<[f64; 2]>,
    /// Not upstream: the neighbour the chamfer's removal takes whole ([`consumed_band`]).
    consumed: Option<Consumed>,
    /// Not upstream (T-7756): a rail split in two, each piece from one of two
    /// vertices to the other: the piece other than `rails[i]`, and the vertex
    /// ([`SplitRail::join`]) that has no edge besides the pieces and the fillet's seam.
    /// Its other vertex is `vertices[i]`, where the tangent face's seam may meet the rail.
    /// Once the fillet has gone the pieces are joined at `join` into one closed edge.
    splits: [Option<SplitRail>; 2],
}

/// Not upstream (T-7756): the second piece of a rail split in two and the vertex the two
/// pieces are joined at ([`RingFilletRemoval::splits`]). A tangent face whose seam an
/// earlier edit moved (a pipe's wall rebuilt by a fillet at its other end) meets the ring
/// at a vertex of its own, away from the ring's seam. So does a pin's side a Boolean joined to
/// its chamfer, where each face kept its own seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SplitRail {
    piece: EdgeId,
    join: VertexId,
}

/// Not upstream: a ring chamfer's neighbour `band` whose far rail `far` lies on the apex
/// circle (a groove's chamfer beside a plug joined back into its hole): the neighbour across the
/// chamfer's other rail runs on to `far`, so the band is left with no area and goes too, and the
/// face beyond `far` meets the other neighbour along it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Consumed {
    band: FaceId,
    far: EdgeId,
}

/// Not upstream: a ring chamfer's removal, planned on a copy of the B-rep.
#[derive(Debug, Clone)]
pub struct PlannedChamferRing(RingFilletRemoval);

impl PlannedChamferRing {
    /// `DoRemoval` on `b`, the B-rep the plan's copy stood for. An opened support
    /// requires a certificate on the newly installed sharp trims before commit.
    ///
    /// # Errors
    ///
    /// Those of the edits.
    pub fn remove(mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        // A split rail is joined after the chamfer has gone: a join that fails is taken back too.
        if self.0.opened_chamfer_supports || self.0.splits.iter().any(Option::is_some) {
            commit_ring_removal(k, b, |k, b| self.0.do_removal(k, b))
        } else {
            self.0.do_removal(k, b)
        }
    }
}

fn commit_ring_removal(
    k: &mut Kernel,
    b: &mut Brep,
    edit: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<()> {
    Context::with_committed_notifications(k, |k| {
        b.with_rollback_untouched(|b| edit(k, b), Result::is_ok)
    })
}

/// Take off an inside toroidal round that consumed its whole planar shoulder. The
/// retained supports are concentric cylinders, so extending them cannot close the
/// gap. Its non-tangent outer rim fixes the missing shoulder's plane; the smaller
/// cylinder continues to that plane. Only complete, unsplit circular rims and a
/// straight cylindrical seam are taken. Existing ring removals run before this.
///
/// A fillet keeps its round and that round's rims as splines, so the torus is read out of the
/// face's surface ([`torus_of`]) and the circles out of the rims ([`circle_of`]), each proved
/// on what it is read from.
///
/// The old round's face becomes the shoulder and both cylindrical faces keep their
/// identities. The edit is transactional, including the new trim certificates.
///
/// # Errors
/// The topology, continuation, and certified-trim errors; cancellation is passed on.
pub fn remove_consumed_shoulder(k: &mut Kernel, b: &mut Brep, face: FaceId) -> Result<bool> {
    let domain = crate::topology::face::p2::uv_domain(b, face)?;
    let read = match torus_of(k, face_surface(b, face)?, &domain) {
        Ok(Some(read)) => read,
        Err(e) if e.is_unported_or_cancelled() && !matches!(e, SolidError::Unported { .. }) => {
            return Err(e)
        }
        // a face that cannot be read as a torus is no round this takes off
        Ok(None) | Err(_) => return Ok(false),
    };
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = read.implicit
    else {
        return Ok(false);
    };
    if read.past_axis {
        return Ok(false);
    }
    let tol = b.tolerance();
    if !(major > minor && minor > tol) {
        return Ok(false);
    }
    let mut about = Axis {
        origin: centre,
        dir: axis,
    };
    let mut rings = Vec::new();
    let mut seam = None;
    for edge in crate::topology::face::p4::edges(b, face, None, false, None)? {
        let sides = edge_faces(b, edge)?;
        if sides.as_slice() == [face] {
            if seam.replace(edge).is_some() {
                return Ok(false);
            }
            continue;
        }
        let Some(across) = sides.iter().copied().find(|&f| f != face) else {
            return Ok(false);
        };
        if sides.len() != 2 || !edge::is_closed(b, edge)? || !edge::is_manifold(b, edge)? {
            return Ok(false);
        }
        let Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) = AnalyticSupport::of(face_surface(b, across)?).map(|s| s.implicit())
        else {
            return Ok(false);
        };
        let rel = origin - about.origin;
        if tan_angle != 0.0
            || !axis.is_parallel_to(about.dir, EFF_ZERO_DEG)
            || (rel - about.dir * rel.dot(about.dir)).length() > tol
        {
            return Ok(false);
        }
        let Some((middle, square, rim)) = circle_of(k, edge_curve(b, edge)?, tol)? else {
            return Ok(false);
        };
        let rel = middle - about.origin;
        let height = rel.dot(about.dir);
        if (rel - about.dir * height).length() > tol
            || square.cross(about.dir).length() * rim > tol
            || (rim - radius).abs() > tol
        {
            return Ok(false);
        }
        let p = [rim, height];
        rings.push((edge, across, p));
    }
    rings.sort_by(|a, z| a.2[0].total_cmp(&z.2[0]));
    let [(_, _, inner_at), (_, _, outer_at)] = rings.as_slice() else {
        return Ok(false);
    };
    if (inner_at[0] - (major - minor)).abs() > tol
        || inner_at[1].abs() > tol
        || outer_at[0] <= inner_at[0] + tol
        || outer_at[0] > major + tol
    {
        return Ok(false);
    }
    let mut rails = profile_rails(k, b, face, &about)?;
    rails.sort_by(|a, z| a.at[0].total_cmp(&z.at[0]));
    let [inner, outer] = rails.as_slice() else {
        return Ok(false);
    };
    if inner.piece.is_some()
        || outer.piece.is_some()
        || inner.into[1].abs() < 0.5
        || outer.into[1] * inner.into[1] >= 0.0
    {
        return Ok(false);
    }
    if inner.into[1] < 0.0 {
        about.dir = -about.dir;
        for (_, _, p) in &mut rings {
            p[1] = -p[1];
        }
    }
    let [(inner_edge, shaft, inner_at), (outer_edge, _, outer_at)] = rings.as_slice() else {
        return Ok(false);
    };
    if inner_at[1].abs() > tol || outer_at[1] >= -tol {
        return Ok(false);
    }
    if !edge::is_tangent_edge(k, b, *inner_edge, TANGENCY_TOL_DEG, false)?
        || edge::is_tangent_edge(k, b, *outer_edge, TANGENCY_TOL_DEG, false)?
    {
        return Ok(false);
    }
    let inner_vertex = edge_vertex(edge::start_vertex(b, *inner_edge)?, *inner_edge)?;
    let old_point = vertex::point(b, inner_vertex)?;
    let shift = about.dir * outer_at[1];
    let new_point = old_point + shift;
    let radial = old_point - about.origin;
    let radial = (radial - about.dir * radial.dot(about.dir)).unitize()?;
    let outside = crate::topology::face::p2::outer_faceuse(b, face)?
        .ok_or_else(|| null("the round has no outer face use"))?;
    let normal = match b.faceuse(outside)?.orientation {
        OrientType::Same => about.dir,
        OrientType::Opposite => -about.dir,
        _ => return Ok(false),
    };
    let centre = about.origin + shift;
    let extent = outer_at[0] + tol;
    let plane = Plane::new(
        centre,
        radial,
        normal.cross(radial),
        Vec2::new(1.0, 1.0),
        &Extent2d::from_bounds(-extent, -extent, extent, extent),
    );
    let support = face_surface(b, *shaft)?;
    let (section, _) = cylinder_section_bounds(
        match support.kind() {
            SurfaceKind::Cone(c) => c,
            _ => return Ok(false),
        },
        &plane,
        tol,
    )?;
    let continued = continue_cylinder(k, support, section, tol)?.unwrap_or_else(|| support.clone());
    let mut plan = RingFilletRemoval::new(face, tol);
    plan.new_vertex = new_point;
    plan.rails = [Some(*inner_edge), Some(*outer_edge)];
    plan.vertices[0] = Some(inner_vertex);
    plan.tan_faces[0] = Some(*shaft);
    plan.opened_chamfer_supports = true;
    for edge in vertex::edges(b, inner_vertex, None)? {
        if edge == *inner_edge || Some(edge) == seam {
            continue;
        }
        if plan.side_edges[0].is_some()
            || edge_faces(b, edge)?.as_slice() != [*shaft]
            || !matches!(edge_curve(b, edge)?.kind(), CurveKind::Line(_))
        {
            return Ok(false);
        }
        let high = edge::start_vertex(b, edge)? != Some(inner_vertex);
        let curve = extend_line_seam(k, edge_curve(b, edge)?, high, shift.length(), tol)?;
        let dropped = curve.drop_point(
            k,
            &curve.natural_interval(),
            new_point,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success || dropped.distance > tol {
            return Err(stopped(RemovalStop::SeamCrossingNotFound));
        }
        plan.side_edges[0] = Some(edge);
        plan.side_at_high[0] = high;
        plan.side_params[0] = dropped.parameter;
        plan.side_curves[0] = Some(curve);
    }
    plan.find_side_edge_extension(k, b, 0, &continued)?;
    let mut circle = edge_curve(b, *inner_edge)?.clone();
    circle.transform(k, &Axis2Placement::new(shift, Vec3::X, Vec3::Y), None)?;
    let inner_edge = *inner_edge;
    let outer_edge = *outer_edge;
    let shaft = *shaft;
    commit_ring_removal(k, b, |k, b| {
        install_extended_surface(k, b, shaft, continued)?;
        if let Some(side) = plan.side_edges[0] {
            let old = edge::interval(b, side)?;
            let span = if plan.side_at_high[0] {
                Extent1d::from_raw(old.min(), plan.side_params[0])
            } else {
                Extent1d::from_raw(plan.side_params[0], old.max())
            };
            install_curve(k, b, side, plan.side_curves[0].take())?;
            edge::set_interval(b, side, &span)?;
            for (owner, trim) in plan.side_uv_owners[0]
                .iter()
                .zip(plan.side_uvs[0].iter_mut())
            {
                if let Some(owner) = owner {
                    let arg = trim
                        .take()
                        .map_or(UvTrimCurveArg::Null, |c| UvTrimCurveArg::New(Box::new(c)));
                    eu1::set_uv_trim_curve(b, *owner, arg, 0.0, true, None)?;
                }
            }
        }
        ignore_status(set_vertex_point(k, b, inner_vertex, new_point))?;
        install_curve(k, b, inner_edge, Some(circle))?;
        with_kernel_callbacks(k, b, |k, b, env| {
            let owner = (env.key_of)(EntityRef::Face(face));
            brep_p2::replace_surface(
                k,
                b,
                env,
                face,
                Surface::from(plane),
                owner,
                brep_p2::OldSurface::Delete,
                false,
            )
        })?;
        if let Some(seam) = seam {
            with_kernel_callbacks(k, b, |k, b, env| {
                crate::topology::brep::p4::delete_edge(
                    k,
                    b,
                    &mut crate::topology::brep::p4::DeleteEnv::from_notify(env),
                    seam,
                    Some(face),
                )
            })?;
        }
        for edge in [inner_edge, outer_edge] {
            let tolerance = edge::tolerance(b, edge)?;
            for eu in b.edge(edge)?.edgeuses.clone() {
                get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
                let owner = eu1::face(b, eu)?.ok_or_else(|| null("a shoulder rail has no face"))?;
                let trim = eu1::uv_trim_curve(b, eu)?
                    .0
                    .ok_or_else(|| uv_trim_not_made(eu))?;
                certified_lift(
                    k,
                    face_surface(b, owner)?,
                    trim,
                    edge_curve(b, edge)?,
                    edge::interval(b, edge)?,
                    tolerance.min(tol),
                )?;
            }
            if edge::tolerance(b, edge)? > tolerance.max(tol) {
                return Err(stopped(RemovalStop::SharpEdgeOffItsFaces));
            }
        }
        b.refresh_cached_topology();
        Ok(())
    })?;
    Ok(true)
}

/// `lNumSamples`: the samples taken along each rail.
const NUM_SAMPLES: u32 = 8;

/// Not upstream: which rails a ring removal takes, a fillet's or a chamfer's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RingRails {
    /// Both rails are tangent to their faces, within this many degrees.
    Tangent(f64),
    /// Neither rail is tangent: the sharp edge is where the two neighbours meet about the axis.
    Chamfer,
}

/// A coaxial axis: a point on it and its unit direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// A point on the axis.
    pub origin: Point3,
    /// The axis's unit direction.
    pub dir: Vec3,
}

/// A surface's line in the `(r, z)` half-plane of `axis`, if it is a plane or a coaxial cone.
#[must_use]
pub fn profile_line(s: &Surface, axis: &Axis, tol: f64) -> Option<([f64; 2], [f64; 2])> {
    match s.kind() {
        SurfaceKind::Plane(p) => {
            let (origin, normal, _) = p.is_planar();
            if !normal.is_parallel_to(axis.dir, EFF_ZERO_DEG) {
                return None;
            }
            let z = (origin - axis.origin).dot(axis.dir);
            Some(([0.0, z], [1.0, 0.0]))
        }
        SurfaceKind::Cone(c) => {
            let cn = c.canonical();
            let dir = cn.origin.z_axis();
            if !dir.is_parallel_to(axis.dir, EFF_ZERO_DEG) {
                return None;
            }
            let rel = cn.origin.origin() - axis.origin;
            let z = rel.dot(axis.dir);
            if (rel - axis.dir * z).length() > tol {
                return None;
            }
            let sense = if dir.dot(axis.dir) < 0.0 { -1.0 } else { 1.0 };
            let slope = sense * det::tan(cn.semi_angle_deg.to_radians());
            let norm = det::hypot(slope, 1.0);
            Some(([cn.radius, z], [slope / norm, 1.0 / norm]))
        }
        _ => None,
    }
}

fn curved_axis(s: &Surface) -> Option<Axis> {
    match s.kind() {
        SurfaceKind::Cone(c) => {
            let cn = c.canonical();
            Some(Axis {
                origin: cn.origin.origin(),
                dir: cn.origin.z_axis(),
            })
        }
        _ => None,
    }
}

/// Not upstream: a ring chamfer's axis between surfaces `s0` and `s1`, the curved one's, and
/// the apex `(r, z)` where their profile lines meet about it.
fn coaxial_apex(s0: &Surface, s1: &Surface, tol: f64) -> std::result::Result<(Axis, [f64; 2]), R> {
    let axis = [s0, s1]
        .into_iter()
        .find_map(curved_axis)
        .ok_or(R::ChamferNeighboursNotCoaxial)?;
    let (Some(l0), Some(l1)) = (profile_line(s0, &axis, tol), profile_line(s1, &axis, tol)) else {
        return Err(R::ChamferNeighboursNotCoaxial);
    };
    let apex = profile_apex(l0, l1).ok_or(R::NotARing)?;
    Ok((axis, apex))
}

/// Not upstream: the intersection `(r, z)` of two profile lines, `None` when parallel.
#[must_use]
pub fn profile_apex(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> Option<[f64; 2]> {
    let (p1, d1) = a;
    let (p2, d2) = b;
    let cross = d1[0] * d2[1] - d1[1] * d2[0];
    if cross.abs() <= EFF_ZERO {
        return None;
    }
    let w = [p2[0] - p1[0], p2[1] - p1[1]];
    let s = (w[0] * d2[1] - w[1] * d2[0]) / cross;
    Some([p1[0] + s * d1[0], p1[1] + s * d1[1]])
}

fn apex_point(axis: Axis, [r, z]: [f64; 2], at: Point3) -> Point3 {
    let w = at - axis.origin;
    let radial = (w - axis.dir * w.dot(axis.dir)).unitize_or_z();
    axis.origin + axis.dir * z + radial * r
}

/// The plane cuts every ruling at `h = -n · (origin - plane_origin + radial) / (n · axis)`.
/// Bound the two radial coefficients by `[-radius, radius]` and project that enclosure
/// onto the plane's UV axes. All differences start in the cylinder's STEP frame.
fn cylinder_section_bounds(
    cylinder: &Cone,
    plane: &Plane,
    tol: f64,
) -> Result<(Extent1d, Extent2d)> {
    use box3::{boxed, dot, scale, subtract};

    let c = cylinder.rev().position();
    let p = plane.position();
    let n = boxed(p.z_axis().to_array());
    let axis = boxed(c.z_axis().to_array());
    let r = cylinder.base_radius();
    let radial = Ivl::new(-r, r);
    let radial_x = boxed(c.x_axis().to_array());
    let radial_y = boxed(c.y_axis().to_array());
    let origin = subtract(boxed(c.origin().to_array()), boxed(p.origin().to_array()));
    let range = |dir| dot(dir, origin) + radial * dot(dir, radial_x) + radial * dot(dir, radial_y);
    let h = (Ivl::from(0.0) - range(n)) / dot(n, axis);
    let padding = Ivl::new(-tol, tol);
    let uv_scale = plane.uv_scale();
    let uv = |dir: Vec3, unit: f64| {
        let dir = boxed(dir.to_array());
        (range(dir) + dot(dir, scale(axis, h)) + padding) / Ivl::from(unit)
    };
    let u = uv(p.x_axis(), uv_scale.x);
    let v = uv(p.y_axis(), uv_scale.y);
    if ![h, u, v].into_iter().all(Ivl::is_finite) {
        return Err(stopped(RemovalStop::SharpCurveNotDecided));
    }
    Ok((
        Extent1d::from_raw(h.lo, h.hi),
        Extent2d::from_bounds(u.lo, v.lo, u.hi, v.hi),
    ))
}

/// Continue a cylindrical support to a section in its own STEP frame. The extended
/// net keeps its existing UV parameters, including the two sides of the seam.
fn continue_cylinder(
    k: &Kernel,
    support: &Surface,
    section: Extent1d,
    tol: f64,
) -> Result<Option<Surface>> {
    let SurfaceKind::Cone(cylinder) = support.kind() else {
        return Err(defect(
            "the ring's cylindrical support was classified before extension",
        ));
    };
    let step = support.step_uv_domain_with_nurb(k)?;
    let span = step.v_interval();
    if section.is_contained_by(&span, 0.0) {
        return Ok(None);
    }
    let below = Ivl::from(span.min()) - Ivl::from(section.min());
    let above = Ivl::from(section.max()) - Ivl::from(span.max());
    let reach = (Ivl::from(below.hi.max(above.hi)) + Ivl::from(tol)).hi;
    let u = cylinder.canonical().swap_uv;
    let uv = cylinder.convert_uv_from_step_to_nurbs(k, Point2::new(step.mid().x, span.min()))?;
    let natural = support.natural_uv_domain_with_nurb(k)?;
    let increasing = if u {
        uv.x < natural.mid().x
    } else {
        uv.y < natural.mid().y
    };
    let (low, high) = if u {
        (BoxSide::UMin, BoxSide::UMax)
    } else {
        (BoxSide::VMin, BoxSide::VMax)
    };
    let (bottom, top) = if increasing { (low, high) } else { (high, low) };
    let sides: Vec<_> = [
        (section.min() < span.min(), bottom),
        (section.max() > span.max(), top),
    ]
    .into_iter()
    .filter_map(|(needed, side)| needed.then_some(side))
    .collect();
    k.check_cancelled(OP)?;
    let analytic = own(
        AnalyticSupport::of(support),
        "a cylinder has an analytic label",
    )?;
    let grown = support.extended_sides_keeping_parameters(k, &sides, Continuity::Natural, reach)?;
    let deviation = grown.source + grown.extension;
    if !deviation.is_finite() || deviation > tol {
        return Err(stopped(RemovalStop::ExtensionDeviates));
    }
    let SurfaceKind::BSpline(form) = grown.surface.kind() else {
        return Err(stopped(RemovalStop::GrownSurfaceNotBSpline));
    };
    k.check_cancelled(OP)?;
    let continued = analytic.build(k, form.clone())?;
    let continued_span = continued.step_uv_domain_with_nurb(k)?.v_interval();
    if !section.is_contained_by(&continued_span, 0.0) {
        return Err(stopped(RemovalStop::SharpCurveNotDecided));
    }
    Ok(Some(continued))
}

fn profile_point(axis: &Axis, p: Point3) -> [f64; 2] {
    let rel = p - axis.origin;
    let z = rel.dot(axis.dir);
    [(rel - axis.dir * z).length(), z]
}

/// Not upstream: a ring chamfer's rail in the `(r, z)` profile: where it is, the unit direction
/// into the neighbour across it, and that neighbour. A rail split in two ([`split_pair`]) is
/// one rail, `piece` its other half.
struct ProfileRail {
    at: [f64; 2],
    into: [f64; 2],
    edge: EdgeId,
    piece: Option<EdgeId>,
    across: FaceId,
}

impl ProfileRail {
    /// Whether `e` is the rail, or a half of it.
    fn holds(&self, e: EdgeId) -> bool {
        e == self.edge || Some(e) == self.piece
    }
}

fn profile_rails(k: &Kernel, b: &mut Brep, face: FaceId, axis: &Axis) -> Result<Vec<ProfileRail>> {
    let mut rails: Vec<ProfileRail> = Vec::new();
    for half in profile_rails_where(k, b, face, axis, |_, _| Ok(true))? {
        // Both halves of a split rail lie on one circle, so either is the whole of it here.
        let mut whole = None;
        for rail in rails.iter_mut().filter(|rail| rail.across == half.across) {
            if rail.piece.is_none() && split_pair(b, rail.edge, half.edge)?.is_some() {
                whole = Some(rail);
                break;
            }
        }
        match whole {
            Some(rail) => rail.piece = Some(half.edge),
            None => rails.push(half),
        }
    }
    Ok(rails)
}

/// [`profile_rails`] across the neighbours `keep` takes only, one for each edge: no other edge
/// is evaluated.
fn profile_rails_where(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    axis: &Axis,
    keep: impl Fn(&Brep, FaceId) -> Result<bool>,
) -> Result<Vec<ProfileRail>> {
    let mut rails = Vec::new();
    for edge in crate::topology::face::p4::edges(b, face, None, false, None)? {
        let mid = edge::interval(b, edge)?.evaluate(0.5);
        for across in edge_faces(b, edge)? {
            if across == face || !keep(b, across)? {
                continue;
            }
            let eu = have(
                edge::edgeuse_of_face(b, edge, Some(across))?,
                RemovalInput::EdgeUseOnFace,
            )?;
            // The face and the neighbour are surfaces of revolution about `axis`, so the rail
            // is a circle about it: one point of it is the whole rail in the profile.
            let options = eu2::StepOffOptions::default();
            let at = eu2::evaluate_binormal_step_off(k, b, eu, mid, 0.0, &options)?;
            let rel = at.point - axis.origin;
            let out = (rel - axis.dir * rel.dot(axis.dir)).unitize_or_z();
            rails.push(ProfileRail {
                at: profile_point(axis, at.point),
                into: [at.binormal.dot(out), at.binormal.dot(axis.dir)],
                edge,
                piece: None,
                across,
            });
        }
    }
    Ok(rails)
}

/// Not upstream: whether the apex `(r, z)` lies off the axis and past each rail from the
/// neighbour across it: on the neighbour's continuation, not within it.
fn apex_past_rails(rails: &[ProfileRail], apex: [f64; 2], tol: f64) -> bool {
    apex_past_rails_but(rails, apex, None, tol)
}

/// Not upstream: [`apex_past_rails`] for every rail but the one across `consumed`, whose
/// neighbour the removal takes whole ([`consumed_band`]): there the apex lies on the far rail.
fn apex_past_rails_but(
    rails: &[ProfileRail],
    apex: [f64; 2],
    consumed: Option<FaceId>,
    tol: f64,
) -> bool {
    apex[0] > tol
        && rails.iter().all(|rail| {
            let past =
                (apex[0] - rail.at[0]) * rail.into[0] + (apex[1] - rail.at[1]) * rail.into[1];
            rail.at[0] > tol && (past < -tol || consumed == Some(rail.across))
        })
}

/// Not upstream: the far rail of the neighbour across `rail` when the chamfer's removal leaves
/// that neighbour with no area and the removal can take it whole: a band from the rail to the
/// apex `(r, z)` about `axis` ([`band_to_apex`]) bounded by `rail`, one other closed edge
/// between two faces lying on the apex circle, and at most its own seams. The other neighbour,
/// run on to the apex, takes the band's place.
fn consumed_band(
    k: &Kernel,
    b: &Brep,
    rail: &ProfileRail,
    axis: &Axis,
    apex: [f64; 2],
    tol: f64,
) -> Result<Option<EdgeId>> {
    let Some(on_apex) = band_to_apex(k, b, rail, axis, apex, tol)? else {
        return Ok(None);
    };
    let &[far] = on_apex.as_slice() else {
        return Ok(None);
    };
    let band = rail.across;
    for e in crate::topology::face::p4::edges(b, band, None, false, None)? {
        if !rail.holds(e) && e != far && edge_faces(b, e)?.iter().any(|&f| f != band) {
            return Ok(None);
        }
    }
    let ring =
        edge_faces(b, far)?.len() == 2 && edge::is_closed(b, far)? && edge::is_manifold(b, far)?;
    Ok(ring.then_some(far))
}

/// Not upstream: the neighbours of `face` that its removal leaves with no area. `face` is a
/// cone (a chamfer about its axis, closed round it or not: an open notch's chamfer is an arc of
/// one) with exactly two coaxial neighbours, whose profile lines meet at an apex past the rail
/// of one of them: the neighbour across the other rail is a band from that rail to the apex
/// ([`band_to_apex`]), a groove's side beside a plug joined back into a notch or a hole. Run on
/// to the apex over the chamfer's place, the first neighbour meets the band's surface along the
/// band's far edge, so the band goes with the chamfer. Empty for any other face. Read on a copy
/// of `b`: stepping off the rails may make UV trim curves.
///
/// # Errors
///
/// The copy's, the topology's and the evaluations' errors.
pub fn bands_left_without_area(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    tol: f64,
) -> Result<Vec<FaceId>> {
    let Some(axis) = curved_axis(face_surface(b, face)?) else {
        return Ok(Vec::new());
    };
    let mut scratch = b.clone_standing_for_self()?;
    let coaxial = |b: &Brep, f: FaceId| Ok(profile_line(face_surface(b, f)?, &axis, tol).is_some());
    let rails = profile_rails_where(k, &mut scratch, face, &axis, coaxial)?;
    let [r0, r1] = rails.as_slice() else {
        return Ok(Vec::new());
    };
    if r0.across == r1.across {
        return Ok(Vec::new());
    }
    let (Some(l0), Some(l1)) = (
        profile_line(face_surface(&scratch, r0.across)?, &axis, tol),
        profile_line(face_surface(&scratch, r1.across)?, &axis, tol),
    ) else {
        return Ok(Vec::new());
    };
    let Some(apex) = profile_apex(l0, l1) else {
        return Ok(Vec::new());
    };
    let mut bands = Vec::new();
    for (band, other) in [(r0, r1), (r1, r0)] {
        if apex_past_rails(std::slice::from_ref(other), apex, tol)
            && band_to_apex(k, &scratch, band, &axis, apex, tol)?
                .is_some_and(|on_apex| !on_apex.is_empty())
        {
            bands.push(band.across);
        }
    }
    Ok(bands)
}

/// Not upstream: the edges on the apex circle of the neighbour across `rail`, when that
/// neighbour is a band from the rail to the apex `(r, z)` about `axis`: on a coaxial surface (a
/// plane, cone or cylinder, whose profile is a line), every other edge of it proved, from its
/// curve data, to lie on that line between the rail and the apex within `tol`
/// ([`edge_toward_apex`]). The face's points lie on its profile line between those of its
/// edges. `None` for any other neighbour, and for one with an edge whose place is not proved.
fn band_to_apex(
    k: &Kernel,
    b: &Brep,
    rail: &ProfileRail,
    axis: &Axis,
    apex: [f64; 2],
    tol: f64,
) -> Result<Option<Vec<EdgeId>>> {
    let band = rail.across;
    if profile_line(face_surface(b, band)?, axis, tol).is_none() {
        return Ok(None);
    }
    let mut on_apex = Vec::new();
    for e in crate::topology::face::p4::edges(b, band, None, false, None)? {
        if rail.holds(e) {
            continue;
        }
        let curve = edge_curve(b, e)?;
        let ivl = edge::interval(b, e)?;
        match edge_toward_apex(k, curve, &ivl, rail.at, axis, apex, tol)? {
            None => return Ok(None),
            Some(true) => on_apex.push(e),
            Some(false) => {}
        }
    }
    Ok(Some(on_apex))
}

/// Not upstream: where `curve` over `ivl` lies on the profile segment from `from` to the apex
/// `(r, z)` about `axis`, within `tol`, along its whole interval ([`exact_profile`]):
/// `Some(true)` at the apex, `Some(false)` on the segment but not all at the apex, `None` off
/// the segment or not proved to lie on it.
fn edge_toward_apex(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    from: [f64; 2],
    axis: &Axis,
    apex: [f64; 2],
    tol: f64,
) -> Result<Option<bool>> {
    let along = [apex[0] - from[0], apex[1] - from[1]];
    let len = det::hypot(along[0], along[1]);
    if len <= tol {
        return Ok(None);
    }
    let unit = [along[0] / len, along[1] / len];
    let Some(ends) = exact_profile(k, curve, ivl, axis, tol)? else {
        return Ok(None);
    };
    // The curve's profile is the segment between `ends`, and the region within `tol` of the
    // segment from `from` to the apex is convex: both ends in it put the whole curve in it.
    let mut at_apex = true;
    for [pr, pz] in ends {
        let w = [pr - from[0], pz - from[1]];
        let s = w[0] * unit[0] + w[1] * unit[1];
        let off = w[0] * unit[1] - w[1] * unit[0];
        if off.abs() > tol || s < -tol || s > len + tol {
            return Ok(None);
        }
        at_apex &= s >= len - tol;
    }
    Ok(Some(at_apex))
}

/// Not upstream: the `(r, z)` profile about `axis` of `curve` over `ivl`, from its curve data,
/// as the two ends of the segment it covers: the one point of a circle about the axis (its plane
/// square to the axis, its centre on it within `tol`), or the ends of a line in a half-plane
/// bounded by the axis (its far end off that half-plane by at most `tol`), whose profile is the
/// segment between its ends'. `None` for any other curve: a spline's samples prove nothing
/// between them.
fn exact_profile(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    axis: &Axis,
    tol: f64,
) -> Result<Option<[[f64; 2]; 2]>> {
    match curve.kind() {
        CurveKind::Ellipse(c) if c.is_circle() => {
            let at = c.position();
            if !at.z_axis().is_parallel_to(axis.dir, EFF_ZERO_DEG) {
                return Ok(None);
            }
            let rel = at.origin() - axis.origin;
            let z = rel.dot(axis.dir);
            if (rel - axis.dir * z).length() > tol {
                return Ok(None);
            }
            let p = [c.x_radius(), z];
            Ok(Some([p, p]))
        }
        CurveKind::Line(_) => {
            let p0 = curve.evaluate_point(k, ivl.evaluate(0.0))?;
            let p1 = curve.evaluate_point(k, ivl.evaluate(1.0))?;
            let radial = |p: Point3| {
                let rel = p - axis.origin;
                rel - axis.dir * rel.dot(axis.dir)
            };
            let (r0, r1) = (radial(p0), radial(p1));
            let r0_len = r0.length();
            if r0_len <= tol {
                return Ok(None);
            }
            let out = r0 * (1.0 / r0_len);
            if r1.dot(axis.dir.cross(out)).abs() > tol || r1.dot(out) < -tol {
                return Ok(None);
            }
            Ok(Some([profile_point(axis, p0), profile_point(axis, p1)]))
        }
        _ => Ok(None),
    }
}

/// Not upstream, a heuristic: a chamfer is narrower than the faces it lies between, a wall or
/// a floor under a chamfer is not. Whether the profile from rail to rail is shorter than each
/// neighbour's reach from its rail along its own profile line: to the farthest point of its
/// other edges (their vertices and middles: exact for a straight or coaxial edge, short of it
/// for any other, towards refusing), or to the axis when the rail is its only edge.
#[cfg(test)]
fn shorter_than_neighbours(
    k: &Kernel,
    b: &Brep,
    rails: &[ProfileRail],
    axis: &Axis,
    tol: f64,
) -> Result<bool> {
    shorter_than_neighbours_but(k, b, rails, axis, None, tol)
}

/// Not upstream: [`shorter_than_neighbours`] but for the neighbour `consumed`, which the removal
/// takes whole ([`consumed_band`]).
fn shorter_than_neighbours_but(
    k: &Kernel,
    b: &Brep,
    rails: &[ProfileRail],
    axis: &Axis,
    consumed: Option<FaceId>,
    tol: f64,
) -> Result<bool> {
    let [r0, r1] = rails else {
        return Ok(false);
    };
    let width = det::hypot(r1.at[0] - r0.at[0], r1.at[1] - r0.at[1]);
    // A neighbour the removal takes whole is narrower by its nature: no wall or floor.
    for rail in rails.iter().filter(|rail| consumed != Some(rail.across)) {
        let mut reach: Option<f64> = None;
        for e in crate::topology::face::p4::edges(b, rail.across, None, false, None)? {
            if rail.holds(e) {
                continue;
            }
            let mid = edge::interval(b, e)?.evaluate(0.5);
            let mut points = vec![edge_curve(b, e)?.evaluate_point(k, mid)?];
            for v in edge::vertices(b, e, None)?.into_iter().flatten() {
                points.push(vertex::point(b, v)?);
            }
            for p in points {
                let [r, z] = profile_point(axis, p);
                let along = (r - rail.at[0]) * rail.into[0] + (z - rail.at[1]) * rail.into[1];
                reach = Some(reach.map_or(along, |most| max2(most, along)));
            }
        }
        let reach = match reach {
            Some(reach) => reach,
            None if rail.into[0] < 0.0 => rail.at[0] / -rail.into[0],
            None => return Ok(false),
        };
        if width + tol >= reach {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream: whether `face`, between neighbours whose profile lines meet at `apex` about
/// `axis`, is a ring chamfer: itself about the axis, the apex past both its rails
/// ([`apex_past_rails`]) but the one across a neighbour it takes whole (`consumed`), and
/// narrower than the other neighbours ([`shorter_than_neighbours`]).
fn chamfer_about(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    axis: &Axis,
    apex: [f64; 2],
    consumed: Option<FaceId>,
    tol: f64,
) -> Result<bool> {
    if profile_line(face_surface(b, face)?, axis, tol).is_none() {
        return Ok(false);
    }
    let rails = profile_rails(k, b, face, axis)?;
    Ok(apex_past_rails_but(&rails, apex, consumed, tol)
        && shorter_than_neighbours_but(k, b, &rails, axis, consumed, tol)?)
}

/// Not upstream: the axis and the profile rails of `face` when it is chamfer-like: closed
/// rails that are not tangent ([`RingFilletRemoval::bounded_as_ring`]) between two faces
/// whose surfaces meet in an apex about the curved one's axis ([`coaxial_apex`]), itself
/// about that axis, the apex past both its rails ([`apex_past_rails`]).
fn chamfer_like(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    tol: f64,
) -> Result<Option<(Axis, Vec<ProfileRail>)>> {
    Ok(
        chamfer_shape(k, b, face, tol)?.and_then(|(axis, apex, rails)| {
            apex_past_rails(&rails, apex, tol).then_some((axis, rails))
        }),
    )
}

/// Not upstream: a ring chamfer's axis, its apex `(r, z)` and its profile rails.
type ChamferShape = (Axis, [f64; 2], Vec<ProfileRail>);

/// Not upstream: [`chamfer_like`] before its apex test: the axis, the apex and the profile
/// rails of `face`.
fn chamfer_shape(k: &Kernel, b: &mut Brep, face: FaceId, tol: f64) -> Result<Option<ChamferShape>> {
    if !RingFilletRemoval::bounded_as_ring(k, b, Some(face), RingRails::Chamfer)? {
        return Ok(None);
    }
    let mut across: Vec<FaceId> = Vec::new();
    for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
        for f in edge_faces(b, e)? {
            if f != face && !across.contains(&f) {
                across.push(f);
            }
        }
    }
    let [f0, f1] = across.as_slice() else {
        return Ok(None);
    };
    let (s0, s1) = (face_surface(b, *f0)?, face_surface(b, *f1)?);
    let Ok((axis, apex)) = coaxial_apex(s0, s1, tol) else {
        return Ok(None);
    };
    if profile_line(face_surface(b, face)?, &axis, tol).is_none() {
        return Ok(None);
    }
    let rails = profile_rails(k, b, face, &axis)?;
    Ok(Some((axis, apex, rails)))
}

/// Not upstream, a heuristic: of two chamfer-like faces across a rail only their widths tell
/// the chamfer from the wall or floor beside it, so `face` is taken for the chamfer beside
/// `beside` only when their kinds say so too: a cone that is no cylinder beside a cylinder or
/// a plane.
fn bevel_beside_wall(b: &Brep, face: FaceId, beside: FaceId) -> Result<bool> {
    let bevel = matches!(face_surface(b, face)?.kind(), SurfaceKind::Cone(c) if !c.is_cylinder());
    let wall = match face_surface(b, beside)?.kind() {
        SurfaceKind::Plane(_) => true,
        SurfaceKind::Cone(c) => c.is_cylinder(),
        _ => false,
    };
    Ok(bevel && wall)
}

/// `pE->GetFaces(sFaces)`.
fn edge_faces(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    edge::faces(b, e, None)
}

/// Not upstream (T-7756): the vertices `[p, q]` of a rail split in two, `a` running from
/// `p` to `q` and `piece` from `q` back to `p`; `None` for edges that are no such pair.
fn split_pair(b: &Brep, a: EdgeId, piece: EdgeId) -> Result<Option<[VertexId; 2]>> {
    let ends = |e: EdgeId| -> Result<Option<(VertexId, VertexId)>> {
        Ok(edge::start_vertex(b, e)?.zip(edge::end_vertex(b, e)?))
    };
    match (ends(a)?, ends(piece)?) {
        (Some((p, q)), Some((q1, p1))) if p != q && p1 == p && q1 == q => Ok(Some([p, q])),
        _ => Ok(None),
    }
}

/// `SM_DEG2RAD`.
fn deg_to_rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

fn is_circle(curve: &Curve) -> bool {
    matches!(curve.kind(), CurveKind::Ellipse(ellipse) if ellipse.is_circle())
}

/// An owned affine seam UV supplies the correspondence between a circular isocurve
/// and the original edge. The two sides of a periodic seam can have different fixed UVs.
struct SeamIso {
    curve: Curve,
    fixed_axis: SurfParamType,
    v0: f64,
    v1: f64,
    uv_interval: Extent1d,
}

impl SeamIso {
    fn from_trim(k: &Kernel, surface: &Surface, trim: &Curve, tol: f64) -> Result<Option<Self>> {
        let Some(part) = bspline_part_with_nurb(trim)? else {
            return Ok(None);
        };
        // Equal homogeneous weights cancel exactly, including on STEP/record splines.
        if part.degree()? != 1
            || part.number_control_points()? != 2
            || (part.is_rational()?
                && !matches!(part.control_points()?, [a, b] if a.w.is_finite() && a.w != 0.0 && a.w == b.w))
        {
            return Ok(None);
        }
        let ends = part.ends()?;
        let (start, end) = (ends.start, ends.end);
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let (fixed_axis, fixed, fixed_span, v0, v1, varying) = if start.x == end.x {
            (
                SurfParamType::U,
                start.x,
                domain.u_interval(),
                start.y,
                end.y,
                domain.v_interval(),
            )
        } else if start.y == end.y {
            (
                SurfParamType::V,
                start.y,
                domain.v_interval(),
                start.x,
                end.x,
                domain.u_interval(),
            )
        } else {
            return Ok(None);
        };
        if v0 == v1
            || !(v1 - v0).is_finite()
            || !fixed.is_finite()
            || !fixed_span.contains_value(fixed, 0.0)
        {
            return Ok(None);
        }
        let curve = surface
            .create_iso_parametric_curve(k, fixed_axis, fixed, tol, None, false)?
            .curve;
        if !is_circle(&curve) || curve.natural_interval() != varying {
            return Ok(None);
        }
        Ok(Some(Self {
            curve,
            fixed_axis,
            v0,
            v1,
            uv_interval: part.natural_interval(),
        }))
    }

    fn edge_parameter(&self, v: f64) -> f64 {
        self.uv_interval
            .evaluate((v - self.v0) / (self.v1 - self.v0))
    }

    /// The arc missing from this end of a meridian or tube circle, measured on the
    /// circle from its natural boundary in the direction of the selected edge end.
    fn missing_arc(
        &self,
        k: &Kernel,
        point: Point3,
        at_high: bool,
        tol: f64,
    ) -> Result<Option<(BoxSide, f64)>> {
        let varying = self.curve.natural_interval();
        let drop = self.curve.drop_point(
            k,
            &varying,
            point,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !drop.success {
            return Err(stopped(RemovalStop::SeamDropStopped));
        }
        if drop.distance <= tol {
            return Ok(None);
        }
        let high = at_high == (self.v1 > self.v0);
        let t = if high { varying.max() } else { varying.min() };
        let evaluated = self.curve.evaluate(k, t, 1, high, true)?;
        let [start, derivative, ..] = evaluated.as_slice() else {
            return Err(defect(
                "a curve evaluated with one derivative gives two vectors",
            ));
        };
        let CurveKind::Ellipse(circle) = self.curve.kind() else {
            return Err(defect("a seam's iso curve is made only from a circle"));
        };
        let center = circle.position().origin();
        let radius = circle.radius();
        let radial = (*start - center).unitize()?;
        let forward = if high { *derivative } else { -*derivative }.unitize()?;
        let target = point - center;
        if (target.length() - radius).abs() > tol || target.dot(radial.cross(forward)).abs() > tol {
            return Err(refused(R::SeamTrimMissesNewVertex));
        }
        let angle = det::atan2(target.dot(forward), target.dot(radial));
        if angle <= 0.0 || !angle.is_finite() {
            return Err(refused(R::SeamTrimMissesNewVertex));
        }
        let side = match (self.fixed_axis == SurfParamType::U, high) {
            (true, false) => BoxSide::VMin,
            (true, true) => BoxSide::VMax,
            (false, false) => BoxSide::UMin,
            (false, true) => BoxSide::UMax,
        };
        // Include the requested vertex in the search interval. Its eventual distance
        // and the entire new pair of pcurves are checked at the original tolerance.
        Ok(Some((side, radius * angle + tol)))
    }
}

/// Replacing geometry invalidates the face's edge uses. The extension kept the old
/// parameters, so each existing pcurve, including either side of a seam, still applies.
pub(super) fn install_extended_surface(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: Surface,
) -> Result<()> {
    let domain = crate::topology::face::p2::uv_domain(b, f)?;
    let mut trims = Vec::new();
    for eu in crate::topology::face::p4::upward_edgeuses(b, f, false, None)? {
        if let (Some(trim), Some(owner)) = eu1::uv_trim_curve(b, eu)? {
            trims.push((owner, trim.clone_for_evaluation()?));
        }
    }
    let owner = b.owner_identity(EntityRef::Face(f));
    with_kernel_callbacks(k, b, |k, b, env| {
        brep_p2::replace_surface(
            k,
            b,
            env,
            f,
            surface,
            owner,
            brep_p2::OldSurface::Delete,
            false,
        )
    })?;
    crate::topology::face::p2::set_uv_domain(b, f, &domain)?;
    for (eu, trim) in trims {
        eu1::set_uv_trim_curve(b, eu, UvTrimCurveArg::New(Box::new(trim)), 0.0, true, None)?;
    }
    Ok(())
}

/// Continue a straight seam along its end span, using the rail gap to bound the search.
pub(super) fn extend_line_seam(
    k: &Kernel,
    curve: &Curve,
    at_high: bool,
    reach: f64,
    tol: f64,
) -> Result<Curve> {
    let ivl = curve.natural_interval();
    let end = if at_high { ivl.max() } else { ivl.min() };
    let pv = curve.evaluate(k, end, 1, true, false)?;
    let [_, d1, ..] = pv.as_slice() else {
        return Err(null("short evaluation"));
    };
    let speed = d1.length();
    if speed.is_nan() || speed <= EFF_ZERO {
        return Err(stopped(RemovalStop::RunOnEndHasNoSpeed));
    }
    let reach_param = (reach + 10.0 * tol) / speed;
    let far = if at_high {
        end + reach_param
    } else {
        end - reach_param
    };
    let part = own(
        bspline_part_with_nurb(curve)?,
        "the seam's B-spline part was checked before it is run on",
    )?;
    match part.create_extended_curve(far, ContinuityType::CInfinity, true)? {
        Some(longer) => Ok(Curve::from(longer)),
        None => Err(stopped(RemovalStop::CurveNotExtended)),
    }
}

impl RingFilletRemoval {
    /// `SmRingFilletRemoval(pFaceToDelete, d3dTolerance)`.
    #[must_use]
    pub fn new(face_to_delete: FaceId, tol_3d: f64) -> Self {
        Self {
            face_to_delete: Some(face_to_delete),
            tol_3d,
            rails: [None; 2],
            tan_faces: [None; 2],
            vertices: [None; 2],
            seam: None,
            side_edges: [None; 2],
            side_at_high: [false; 2],
            side_params: [0.0; 2],
            side_curves: [None, None],
            side_uvs: Default::default(),
            side_uv_owners: [[None; 2]; 2],
            new_vertex: Point3::UNDEF,
            new_edge_curve: None,
            tan_domains: [None; 2],
            continued_cylinder: None,
            opened_chamfer_supports: false,
            not_exact: false,
            kind: RingRails::Tangent(TANGENCY_TOL_DEG),
            axis: None,
            apex: None,
            consumed: None,
            splits: [None; 2],
        }
    }

    /// Not upstream: takes `rails` ([`RingRails`]) instead of tangent rails at 2 degrees.
    #[must_use]
    pub const fn for_rails(mut self, rails: RingRails) -> Self {
        self.kind = rails;
        self
    }

    /// `NotExact`: [`RingFilletRemoval::remove_face`] failed because the sharp edge would
    /// need a surface or an edge continued past its domain.
    #[must_use]
    pub const fn not_exact(&self) -> bool {
        self.not_exact
    }

    /// `GetSharpEdge`: the edge the fillet became (after a successful
    /// [`RingFilletRemoval::remove_face`]).
    #[must_use]
    pub const fn sharp_edge(&self) -> Option<EdgeId> {
        self.rails[0]
    }

    /// `IsRing(pFace, dTangencyTolDeg)`: `face` is bounded as a ring fillet: two closed
    /// tangent manifold edges, and at most one edge whose only face is `face` (its
    /// seam). Nothing about the surface is checked.
    ///
    /// # Errors
    ///
    /// Those of the edge queries and of `IsTangentEdge` (which may make UV trim curves).
    pub fn is_ring(
        k: &Kernel,
        b: &mut Brep,
        face: Option<FaceId>,
        tangency_tol_deg: f64,
    ) -> Result<bool> {
        Self::bounded_as_ring(k, b, face, RingRails::Tangent(tangency_tol_deg))
    }

    /// Not upstream: [`Self::is_ring`] for `kind` rails; a mix of the two kinds is no ring.
    ///
    /// # Errors
    ///
    /// As [`Self::is_ring`].
    pub fn bounded_as_ring(
        k: &Kernel,
        b: &mut Brep,
        face: Option<FaceId>,
        kind: RingRails,
    ) -> Result<bool> {
        let Some(face) = face else {
            return Ok(false);
        };
        let edges = crate::topology::face::p4::edges(b, face, None, false, None)?;
        let (mut rails, mut seams) = (0u32, 0u32);
        // Not upstream (T-7756): open edges of the rails' kind, each with the face across it.
        let mut pieces: Vec<(EdgeId, FaceId)> = Vec::new();
        for e in edges {
            let faces = edge_faces(b, e)?;
            if faces.len() == 1 && faces.first() == Some(&face) {
                seams += 1;
                continue;
            }
            if edge::is_manifold(b, e)?
                && match kind {
                    RingRails::Tangent(tol) => edge::is_tangent_edge(k, b, e, tol, false)?,
                    RingRails::Chamfer => !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?,
                }
            {
                if edge::is_closed(b, e)? {
                    rails += 1;
                    continue;
                }
                if let Some(&across) = faces.iter().find(|&&f| f != face) {
                    pieces.push((e, across));
                    continue;
                }
            }
            return Ok(false);
        }
        // A rail split in two: two open edges against one face, each from the other's end
        // to its start.
        while let Some((a, across)) = pieces.pop() {
            let Some(at) = pieces.iter().position(|&(_, f)| f == across) else {
                return Ok(false);
            };
            let Some(&(piece, _)) = pieces.get(at) else {
                return Ok(false);
            };
            pieces.retain(|&(e, _)| e != piece);
            if split_pair(b, a, piece)?.is_none() {
                return Ok(false);
            }
            rails += 1;
        }
        Ok(rails == 2 && seams <= 1)
    }

    /// `RemoveFace`: collects the ring's topology, intersects the tangent surfaces,
    /// finds the side edges' extensions, then edits the B-rep. A failed chamfer
    /// removal restores the input topology and geometry and discards edit notifications.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a face that is not a removable ring fillet or when the sharp edge
    /// cannot be found exactly ([`RingFilletRemoval::not_exact`] then tells); those of
    /// the intersections and the edits. For chamfers, also the snapshot errors
    /// of [`Brep::snapshot`].
    pub fn remove_face(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        let chamfer = self.kind == RingRails::Chamfer;
        if chamfer {
            k.check_cancelled(OP)?;
            // Collecting the topology can make UV trims before we know whether the
            // supports need opening. Include those writes in the transaction.
            return commit_ring_removal(k, b, |k, b| {
                self.plan(k, b)?;
                self.do_removal(k, b)
            });
        }
        self.plan(k, b)?;
        if self.splits.iter().any(Option::is_some) {
            // Not upstream (T-7756): a split rail is joined after the fillet has gone, so a
            // join that fails leaves the input as it was.
            commit_ring_removal(k, b, |k, b| self.do_removal(k, b))
        } else {
            self.do_removal(k, b)
        }
    }

    /// The stages of [`Self::remove_face`] before the B-rep changes. `CollectRingTopology`
    /// may make UV trim curves on `b`.
    fn plan(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        self.collect_ring_topology(k, b)?;
        self.plan_sharp_edge(k, b)
    }

    fn plan_sharp_edge(&mut self, k: &Kernel, b: &Brep) -> Result<()> {
        let faces = [self.tan_face(0)?, self.tan_face(1)?];
        // The sharp edge lies off the trimmed faces. Copy their supports without their
        // owners, so planning can open the analytic windows without editing the body.
        let mut supports = [
            face_surface(b, faces[0])?.clone(),
            face_surface(b, faces[1])?.clone(),
        ];
        self.open_chamfer_supports(k, faces, &mut supports)?;
        self.intersect_tangent_surfaces(k, b, &supports)?;
        for (ii, support) in supports.iter().enumerate() {
            self.find_side_edge_extension(k, b, ii, support)?;
        }
        Ok(())
    }

    fn open_chamfer_supports(
        &mut self,
        k: &Kernel,
        [first, second]: [FaceId; 2],
        [a, b]: &mut [Surface; 2],
    ) -> Result<()> {
        if self.kind != RingRails::Chamfer {
            return Ok(());
        }
        let is_cylinder =
            |s: &Surface| matches!(s.kind(), SurfaceKind::Cone(c) if c.is_cylinder_class());
        let (plane, cylinder, face) = match (a.kind(), b.kind()) {
            (SurfaceKind::Plane(_), _) if is_cylinder(b) => (a, b, second),
            (_, SurfaceKind::Plane(_)) if is_cylinder(a) => (b, a, first),
            _ => return Ok(()),
        };
        let SurfaceKind::Plane(plane) = plane.kind_mut() else {
            return Err(defect("the ring's plane was classified before extension"));
        };
        let SurfaceKind::Cone(section_cylinder) = cylinder.kind() else {
            return Err(defect(
                "the ring's cylinder was classified before extension",
            ));
        };
        let (section, domain) = cylinder_section_bounds(section_cylinder, plane, self.tol_3d)?;
        let old = plane.natural_uv_domain();
        if !domain.is_contained_by(&old, 0.0) {
            plane.update_analytical_domain(&old.union(&domain));
            self.opened_chamfer_supports = true;
        }
        if let Some(continued) = continue_cylinder(k, cylinder, section, self.tol_3d)? {
            self.continued_cylinder = Some((face, Box::new(continued.clone())));
            *cylinder = continued;
            self.opened_chamfer_supports = true;
        }
        Ok(())
    }

    /// Not upstream: whether `face` is a ring chamfer, decided from its geometry before any
    /// stage runs: chamfer-like ([`chamfer_like`]), the bevel of any chamfer-like face across
    /// a rail ([`bevel_beside_wall`]), and narrower than both neighbours
    /// ([`shorter_than_neighbours`]).
    /// For a ring chamfer, `CollectRingTopology` on `scratch`, a copy standing for the B-rep,
    /// whose refusals are then the ring removal's own; `None` for any other face.
    fn ring_chamfer(
        k: &Kernel,
        scratch: &mut Brep,
        face: FaceId,
        tol_3d: f64,
    ) -> Result<Option<Self>> {
        let Some((axis, apex, rails)) = chamfer_shape(k, scratch, face, tol_3d)? else {
            return Ok(None);
        };
        // A rail the apex is not past: the neighbour across it may be one the removal takes
        // whole, at most one of the two.
        let mut consumed = None;
        if !apex_past_rails(&rails, apex, tol_3d) {
            for rail in &rails {
                if consumed.is_some() {
                    break;
                }
                consumed =
                    consumed_band(k, scratch, rail, &axis, apex, tol_3d)?.map(|far| Consumed {
                        band: rail.across,
                        far,
                    });
            }
            let band = consumed.map(|c| c.band);
            if band.is_none() || !apex_past_rails_but(&rails, apex, band, tol_3d) {
                return Ok(None);
            }
        }
        for rail in &rails {
            if chamfer_like(k, scratch, rail.across, tol_3d)?.is_some()
                && !bevel_beside_wall(scratch, face, rail.across)?
            {
                return Ok(None);
            }
        }
        if !shorter_than_neighbours_but(
            k,
            scratch,
            &rails,
            &axis,
            consumed.map(|c| c.band),
            tol_3d,
        )? {
            return Ok(None);
        }
        let mut removal = Self::new(face, tol_3d).for_rails(RingRails::Chamfer);
        removal.consumed = consumed;
        removal.collect_ring_topology(k, scratch)?;
        Ok(Some(removal))
    }

    /// Not upstream: the removal of the ring chamfer `face`, planned on
    /// `scratch`, a copy standing for the B-rep, which is not read; `None` when `face` is no
    /// ring chamfer. A ring chamfer's refusals from there on are the ring removal's own.
    ///
    /// # Errors
    ///
    /// Those of [`Self::remove_face`] before its edit, and every stage failure.
    pub fn planned_chamfer(
        k: &Kernel,
        scratch: &mut Brep,
        face: FaceId,
        tol_3d: f64,
    ) -> Result<Option<PlannedChamferRing>> {
        let Some(mut removal) = Self::ring_chamfer(k, scratch, face, tol_3d)? else {
            return Ok(None);
        };
        if removal.consumed.is_some() {
            removal.plan_taking_band(k, scratch)?;
        } else {
            removal.plan_sharp_edge(k, scratch)?;
        }
        Ok(Some(PlannedChamferRing(removal)))
    }

    fn rail(&self, i: usize) -> Result<EdgeId> {
        own(self.rails.get(i).copied().flatten(), "the ring's rails, tangent faces and vertices are found for both indices before any is read")
    }

    fn tan_face(&self, i: usize) -> Result<FaceId> {
        own(self.tan_faces.get(i).copied().flatten(), "the ring's rails, tangent faces and vertices are found for both indices before any is read")
    }

    fn vertex(&self, i: usize) -> Result<VertexId> {
        own(self.vertices.get(i).copied().flatten(), "the ring's rails, tangent faces and vertices are found for both indices before any is read")
    }

    fn side_edge(&self, i: usize) -> Option<EdgeId> {
        self.side_edges.get(i).copied().flatten()
    }

    fn side_at_high(&self, i: usize) -> Result<bool> {
        self.side_at_high
            .get(i)
            .copied()
            .ok_or_else(|| null("side index"))
    }

    /// Not upstream: which rail is across the band the removal takes whole ([`Consumed`]).
    fn consumed_rail(&self, consumed: Consumed) -> Result<usize> {
        (0..2)
            .find(|&ii| self.tan_faces.get(ii).copied().flatten() == Some(consumed.band))
            .ok_or_else(|| defect("the band the removal takes is across one of its rails"))
    }

    /// Not upstream: the plan of a removal that takes a band whole ([`Consumed`]): the sharp
    /// edge is the band's far rail, already on the face beyond it and, lying on the apex circle,
    /// on the other neighbour's surface. That neighbour has no seam at its rail's vertex (its
    /// rail glues onto the far rail as it is), and the face beyond is neither the chamfer nor it.
    /// Its domain is opened to take the far rail in.
    fn plan_taking_band(&mut self, k: &Kernel, b: &Brep) -> Result<()> {
        let consumed = own(self.consumed, "the band is set before the plan")?;
        let ii = self.consumed_rail(consumed)?;
        let other = usize::from(ii == 0);
        if self.side_edge(other).is_some() {
            return Err(refused(R::RailVertexHasOtherEdges));
        }
        let face = have(self.face_to_delete, RemovalInput::FaceToDelete)?;
        let neighbour = self.tan_face(other)?;
        let beyond: Vec<FaceId> = edge_faces(b, consumed.far)?
            .into_iter()
            .filter(|&f| f != consumed.band)
            .collect();
        if !matches!(beyond.as_slice(), [f] if *f != face && *f != neighbour) {
            return Err(refused(R::RailsNotBetweenTwoFaces));
        }
        let far_vertex = edge_vertex(edge::start_vertex(b, consumed.far)?, consumed.far)?;
        self.new_vertex = vertex::point(b, far_vertex)?;
        let far = edge_curve(b, consumed.far)?;
        if !self.lies_on_apex(k, far)? {
            return Err(refused(R::TangentSurfacesDoNotMeet));
        }
        *self
            .tan_domains
            .get_mut(other)
            .ok_or_else(|| null("side index"))? = Some(super::chain_edit::support_domain(
            k,
            face_surface(b, neighbour)?,
            far,
        )?);
        self.opened_chamfer_supports = true;
        Ok(())
    }

    /// Not upstream: `DoRemoval` for a removal that takes a band whole ([`Consumed`]): the
    /// chamfer and the band go with their seams and the rail between them, and the other
    /// neighbour's rail is glued onto the band's far rail, whose trim on that neighbour is made
    /// and certified.
    fn do_removal_taking_band(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        consumed: Consumed,
    ) -> Result<()> {
        let taken = self.consumed_rail(consumed)?;
        let other = usize::from(taken == 0);
        let neighbour = self.tan_face(other)?;
        with_kernel_callbacks(k, b, |_k, b, env| {
            let this = Some(NotifyArg::Object(brep_p2::brep_ref(b)));
            brep_p2::notify(b, env, None, NotifyOperation::PreEdit, [this, None, None])
        })?;
        let face_to_delete = own(
            self.face_to_delete.take(),
            "the face to delete is set when the removal is made",
        )?;
        for gone in [face_to_delete, consumed.band] {
            with_kernel_callbacks(k, b, |k, b, env| {
                brep_p3::delete_face(
                    k,
                    b,
                    env,
                    &mut Marks::default(),
                    gone,
                    DeleteFaceOptions {
                        delete_edges_vertices: true,
                        do_region_nesting: false,
                        region_to_keep: None,
                    },
                )
            })?;
        }
        self.seam = None;
        // The rail between the two faces went with them, whole or split.
        *self
            .splits
            .get_mut(taken)
            .ok_or_else(|| null("rail index"))? = None;
        self.join_split_rails(k, b)?;
        let (rail, rail_vertex) = (self.rail(other)?, self.vertex(other)?);

        let far = consumed.far;
        let far_vertex = edge_vertex(edge::start_vertex(b, far)?, far)?;
        // (status ignored)
        ignore_status(set_vertex_point(k, b, rail_vertex, self.new_vertex))?;
        let orient = self.runs_with(k, b, far, rail)?;
        let rail_tol = edge::tolerance(b, rail)?;
        let far_ivl = edge::interval(b, far)?;
        // deletes the rail's curve and UV trims
        install_curve(k, b, rail, None)?;
        edge::set_interval(b, rail, &far_ivl)?;
        crate::topology::brep::p5::glue_vertices(k, b, Some(far_vertex), Some(rail_vertex), None)?;
        with_kernel_callbacks(k, b, |k, b, env| {
            glue_edges(k, b, env, far, orient, 0.0, rail)
        })?;
        self.rails = [Some(far); 2];
        self.vertices = [Some(far_vertex); 2];

        let kept = crate::topology::face::p2::uv_domain(b, neighbour)?;
        if let Some(domain) = self.tan_domains.get(other).copied().flatten() {
            super::chain_edit::include_trim(k, b, neighbour, domain)?;
        }
        let eu = have(
            edge::edgeuse_of_face(b, far, Some(neighbour))?,
            RemovalInput::EdgeUseOnFace,
        )?;
        get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        let Some(uv) = eu1::uv_trim_curve(b, eu)?.0 else {
            return Err(uv_trim_not_made(eu));
        };
        // A trim widens its edge to twice its distance from the face.
        let far_tol = edge::tolerance(b, far)?;
        if far_tol > max2(rail_tol, self.tol_3d) {
            return Err(stopped(RemovalStop::SharpEdgeOffItsFaces));
        }
        k.check_cancelled(OP)?;
        certified_lift(
            k,
            face_surface(b, neighbour)?,
            uv,
            edge_curve(b, far)?,
            edge::interval(b, far)?,
            rail_tol.min(self.tol_3d),
        )?;
        let bounds = uv
            .certified_bounding_box(k, &uv.natural_interval())?
            .ok_or_else(|| stopped(RemovalStop::NoCertifiedBox))?;
        // The grown domain was a window to make the trim in: the face keeps its own and its trim's.
        let domain = kept.union(&Extent2d::from_extent3d(&bounds));
        crate::topology::face::p2::set_uv_domain(b, neighbour, &domain)?;
        Ok(())
    }

    /// Whether the rail `other` runs the way `rail` does: their tangents at the middle of
    /// `rail` and across from it.
    ///
    /// Not upstream (T-7756): `other`'s tangent is taken across from `rail`'s middle, not at
    /// its own. A rail joined from two pieces starts where they met, and a plug's rim where its
    /// seam is, away from the other rail's start: the rails' middles are then a quarter turn
    /// or more apart, and their tangents there say nothing of the way they run.
    /// A drop that fails takes the tangent at `other`'s own middle, so it never stops a
    /// removal on its own.
    fn runs_with(&self, k: &Kernel, b: &Brep, rail: EdgeId, other: EdgeId) -> Result<OrientType> {
        // (SmCurve's default: non-zero tangents)
        let pv = edge_curve(b, rail)?.evaluate(
            k,
            edge::interval(b, rail)?.evaluate(0.5),
            1,
            true,
            true,
        )?;
        let [mid, along, ..] = pv.as_slice() else {
            return Err(null("short evaluation"));
        };
        let c = edge_curve(b, other)?;
        let ivl = edge::interval(b, other)?;
        let at = c
            .drop_point(
                k,
                &ivl,
                *mid,
                None,
                self.tol_3d,
                None,
                SolverOperation::Minimize,
            )
            .ok()
            .filter(|d| d.success)
            .map_or_else(|| ivl.evaluate(0.5), |d| d.parameter);
        let pv = c.evaluate(k, at, 1, true, true)?;
        let across = pv.get(1).copied().ok_or_else(|| null("short evaluation"))?;
        Ok(if along.dot(across) > 0.0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        })
    }

    /// `CollectRingTopology`: the rails, the tangent faces, the rails' vertices, the
    /// fillet's seam and the tangent faces' seams at the vertices.
    fn collect_ring_topology(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        let fil_face = have(self.face_to_delete, RemovalInput::FaceToDelete)?;
        if !Self::bounded_as_ring(k, b, Some(fil_face), self.kind)? {
            return Err(refused(R::NotARing));
        }

        let edges = crate::topology::face::p4::edges(b, fil_face, None, false, None)?;
        let mut rail = 0usize;
        // Not upstream (T-7756): the second piece of a split rail, by its tangent face.
        let mut second: Vec<(EdgeId, FaceId)> = Vec::new();
        for e in edges {
            let faces = edge_faces(b, e)?;
            if faces.len() == 1 && faces.first() == Some(&fil_face) {
                self.seam = Some(e);
                continue;
            }
            let [f0, f1] = faces.as_slice() else {
                return Err(refused(R::EdgeNotBetweenTwoFaces));
            };
            let other = if *f0 == fil_face { *f1 } else { *f0 };
            if !edge::is_closed(b, e)?
                && self.tan_faces.iter().take(rail).any(|&f| f == Some(other))
            {
                second.push((e, other));
                continue;
            }
            if rail > 1 {
                return Err(refused(R::MoreThanTwoRails));
            }
            *self.rails.get_mut(rail).ok_or_else(|| null("rail index"))? = Some(e);
            *self
                .tan_faces
                .get_mut(rail)
                .ok_or_else(|| null("rail index"))? = Some(other);
            rail += 1;
        }
        for (piece, across) in second {
            let ii = (0..rail)
                .find(|&ii| self.tan_faces.get(ii).copied().flatten() == Some(across))
                .ok_or_else(|| defect("a rail's second piece is across a rail's face"))?;
            let ends = split_pair(b, self.rail(ii)?, piece)?;
            let (Some(ends), None) = (ends, self.splits.get(ii).copied().flatten()) else {
                return Err(refused(R::NotARing));
            };
            // The vertex joined is the one without another edge than the pieces and the
            // fillet's seam; the other keeps the rail's place.
            let only_ring = |v: VertexId| -> Result<bool> {
                for e in vertex::edges(b, v, None)? {
                    if e != self.rail(ii)? && e != piece && Some(e) != self.seam {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let [p, q] = ends;
            let (join, keep) = if only_ring(p)? {
                (p, q)
            } else if only_ring(q)? {
                (q, p)
            } else {
                return Err(refused(R::RailVertexHasOtherEdges));
            };
            *self.splits.get_mut(ii).ok_or_else(|| null("rail index"))? =
                Some(SplitRail { piece, join });
            *self
                .vertices
                .get_mut(ii)
                .ok_or_else(|| null("rail index"))? = Some(keep);
        }
        if rail != 2
            || self.tan_faces[0] == self.tan_faces[1]
            || self.tan_faces[0] == Some(fil_face)
            || self.tan_faces[1] == Some(fil_face)
        {
            return Err(refused(R::RailsNotBetweenTwoFaces));
        }
        for ii in 0..2 {
            let surface = crate::topology::face::p2::surface(b, self.tan_face(ii)?)?;
            match surface {
                Some(s) if s.is_kind_of(BSplineSurface::TYPE)? => {}
                _ => return Err(refused(R::TangentFaceNotBSpline)),
            }
            if self.splits.get(ii).copied().flatten().is_some() {
                continue;
            }
            let rail = self.rail(ii)?;
            let v = edge_vertex(edge::start_vertex(b, rail)?, rail)?;
            *self
                .vertices
                .get_mut(ii)
                .ok_or_else(|| null("rail index"))? = Some(v);
        }

        if matches!(self.kind, RingRails::Chamfer) {
            self.chamfer_apex(k, b)?;
        }

        // The fillet's seam joins the two rails' vertices (or, on a split rail, either of
        // its two).
        if let Some(seam) = self.seam {
            let v0 = edge::start_vertex(b, seam)?;
            let v1 = edge::other_vertex(b, seam, v0)?;
            let on = |v: Option<VertexId>, ii: usize| {
                v.is_some()
                    && (v == self.vertices.get(ii).copied().flatten()
                        || self
                            .splits
                            .get(ii)
                            .copied()
                            .flatten()
                            .is_some_and(|s| Some(s.join) == v))
            };
            if !((on(v0, 0) && on(v1, 1)) || (on(v0, 1) && on(v1, 0))) {
                return Err(refused(R::SeamDoesNotJoinRails));
            }
        }

        // At each rail's vertex, besides the rail and the fillet's seam: at most one seam
        // of the tangent face (an edge whose only face it is).
        for ii in 0..2 {
            let v = self.vertex(ii)?;
            let (rail, tan_face) = (self.rail(ii)?, self.tan_face(ii)?);
            let piece = self.splits.get(ii).copied().flatten().map(|s| s.piece);
            for e in vertex::edges(b, v, None)? {
                if e == rail || Some(e) == self.seam || Some(e) == piece {
                    continue;
                }
                let faces = edge_faces(b, e)?;
                if self.side_edge(ii).is_some()
                    || faces.len() != 1
                    || faces.first() != Some(&tan_face)
                    || edge::is_closed(b, e)?
                {
                    return Err(refused(R::RailVertexHasOtherEdges));
                }
                let at_high = edge::start_vertex(b, e)? != Some(v);
                *self
                    .side_edges
                    .get_mut(ii)
                    .ok_or_else(|| null("side index"))? = Some(e);
                *self
                    .side_at_high
                    .get_mut(ii)
                    .ok_or_else(|| null("side index"))? = at_high;
            }
        }
        Ok(())
    }

    /// A chamfer's axis, from its curved neighbour, and the apex of its two profiles.
    fn chamfer_apex(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        let s0 = face_surface(b, self.tan_face(0)?)?;
        let s1 = face_surface(b, self.tan_face(1)?)?;
        let (axis, apex) = coaxial_apex(s0, s1, self.tol_3d).map_err(refused)?;
        let face = have(self.face_to_delete, RemovalInput::FaceToDelete)?;
        let consumed = self.consumed.map(|c| c.band);
        if !chamfer_about(k, b, face, &axis, apex, consumed, self.tol_3d)? {
            return Err(refused(R::NotARing));
        }
        self.axis = Some(axis);
        self.apex = Some(apex);
        Ok(())
    }

    /// Not upstream: whether `c` lies on the chamfer's apex circle; always so for tangent rails.
    fn lies_on_apex(&self, k: &Kernel, c: &Curve) -> Result<bool> {
        let (Some(axis), Some([r, z])) = (self.axis, self.apex) else {
            return Ok(true);
        };
        let ivl = c.natural_interval();
        for f in [0.1, 0.35, 0.6, 0.85] {
            let pv = c.evaluate(k, ivl.evaluate(f), 1, true, true)?;
            let [p, ..] = pv.as_slice() else {
                return Err(null("short evaluation"));
            };
            let rel = *p - axis.origin;
            let along = rel.dot(axis.dir);
            let off = (rel - axis.dir * along).length();
            if (off - r).abs() > self.tol_3d || (along - z).abs() > self.tol_3d {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `IntersectTangentSurfaces`: the sharp edge, where the two tangent faces' surfaces
    /// meet, the closed curve nearest to the rails, running as rail 0 and starting at the
    /// new vertex: where the sharp edge crosses a tangent face's seam (its seam edge is to
    /// run on to it), or where the curve starts when neither tangent face has a seam at
    /// the rail.
    #[allow(clippy::too_many_lines)]
    fn intersect_tangent_surfaces(
        &mut self,
        k: &Kernel,
        b: &Brep,
        supports: &[Surface; 2],
    ) -> Result<()> {
        let tol = self.tol_3d;
        let [surf0, surf1] = supports;
        let ssi = surf0.global_surface_intersect(
            k,
            &surf0.natural_uv_domain_with_nurb(k)?,
            surf1,
            &surf1.natural_uv_domain_with_nurb(k)?,
            [true, true],
            Some(tol / 4.0),
            Some(deg_to_rad(20.0)),
        )?;
        let mut curves_3d: Vec<Option<Curve>> = ssi.curves_3d.into_iter().map(Some).collect();

        // The rails' samples, and how far apart the rails are: a sharp edge lies within a
        // few chords of its fillet's rails (r tan(phi/2) from each, the chord being
        // 2 r sin(phi/2), for faces turning by phi < 170 degrees: within 6 chords).
        let mut rail_pts: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
        for (ii, pts) in rail_pts.iter_mut().enumerate() {
            let prim = have(
                eu1::primary_edgeuse(b, self.rail(ii)?)?,
                RemovalInput::PrimaryEdgeUse,
            )?;
            for kk in 0..NUM_SAMPLES {
                let t = (f64::from(kk) + 0.5) / f64::from(NUM_SAMPLES);
                pts.push(normalized_evaluate_read_only(k, b, prim, t, false, false)?.point);
            }
        }
        let mut chord = 0.0;
        {
            let rail1 = self.rail(1)?;
            let rail1_ivl = edge::interval(b, rail1)?;
            let rail1_curve = edge_curve(b, rail1)?;
            for &p in &rail_pts[0] {
                let d = rail1_curve.drop_point(
                    k,
                    &rail1_ivl,
                    p,
                    None,
                    tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                if !d.success {
                    return Err(stopped(RemovalStop::RailDropStopped));
                }
                chord = max2(chord, d.distance);
            }
        }
        // A chamfer's sharp edge is the apex circle, at the apex's distance from the rails.
        let reach = match (
            self.axis,
            self.apex,
            rail_pts[0].first(),
            rail_pts[1].first(),
        ) {
            (Some(axis), Some(rz), Some(&a), Some(&a1)) => {
                max2(
                    apex_point(axis, rz, a).distance(a),
                    apex_point(axis, rz, a1).distance(a1),
                ) + tol
            }
            _ => 6.0 * chord,
        };

        // The closed curve every rail sample lies within reach of, the nearest.
        let mut found = curves_3d.len();
        let mut best = BIG_DOUBLE;
        // a drop that stopped proves nothing about the distance (#15034 rule 5)
        let mut undecided = false;
        for (cc, c) in curves_3d.iter().enumerate() {
            let Some(c) = c else {
                continue;
            };
            if c.is_degenerate(k, tol, None)? || !c.is_closed(k, &c.natural_interval(), tol)? {
                continue;
            }
            if !self.lies_on_apex(k, c)? {
                continue;
            }
            let mut worst = 0.0;
            'rails: for pts in &rail_pts {
                for &p in pts {
                    if worst > reach {
                        break 'rails;
                    }
                    let d = c.drop_point(
                        k,
                        &c.natural_interval(),
                        p,
                        None,
                        tol,
                        None,
                        SolverOperation::Minimize,
                    )?;
                    worst = if d.success {
                        max2(worst, d.distance)
                    } else {
                        undecided = true;
                        BIG_DOUBLE
                    };
                }
            }
            if worst <= reach && worst < best {
                best = worst;
                found = cc;
            }
        }
        let Some(mut sharp) = curves_3d.get_mut(found).and_then(Option::take) else {
            // (an undecided drop proves no inexactness)
            self.not_exact = !undecided;
            return Err(no_sharp_curve(undecided));
        };
        if bspline_part(&sharp).is_none() {
            return Err(curve_without_net(None, &sharp));
        }

        // Run as rail 0.
        {
            let rail0 = self.rail(0)?;
            let rail0_curve = edge_curve(b, rail0)?;
            let mid = edge::interval(b, rail0)?.evaluate(0.5);
            // (SmCurve's default: non-zero tangents)
            let pv = rail0_curve.evaluate(k, mid, 1, true, true)?;
            let [p0, p1, ..] = pv.as_slice() else {
                return Err(null("short evaluation"));
            };
            let d = sharp.drop_point(
                k,
                &sharp.natural_interval(),
                *p0,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            if !d.success {
                return Err(stopped(RemovalStop::SharpDropStopped));
            }
            // (SmBSplineCurve's default: exact tangents)
            let qv = sharp.evaluate(k, d.parameter, 1, true, false)?;
            let [_, q1, ..] = qv.as_slice() else {
                return Err(null("short evaluation"));
            };
            // the rail's own direction: its edge's orientation on the curve
            if p1.dot(*q1) < 0.0 {
                let old = sharp.natural_interval();
                sharp.reverse_parameterization(k, &old)?;
            }
        }

        // The new vertex: where the sharp edge crosses a tangent face's seam at its rail's
        // vertex.
        let ivl = sharp.natural_interval();
        let mut start_at = ivl.min();
        let mut have_vertex = false;
        for ii in 0..2 {
            let Some(side) = self.side_edge(ii) else {
                continue;
            };
            let side_curve = edge_curve(b, side)?.clone();
            if bspline_part(&side_curve).is_none() {
                return Err(curve_without_net(Some(side), &side_curve));
            }
            let none = CurveIntersectOptions::<NoObject>::default();
            let mut solutions = sharp.global_curve_intersect(
                k,
                &ivl,
                &side_curve,
                &side_curve.natural_interval(),
                tol,
                &none,
            )?;
            if solutions.is_empty() {
                let linear = side_curve.is_linear(k, tol, false)?.linear;
                let (longer, search) = if linear {
                    let longer =
                        extend_line_seam(k, &side_curve, self.side_at_high(ii)?, reach, tol)?;
                    let search = longer.natural_interval();
                    (longer, search)
                } else if is_circle(&side_curve) {
                    Self::extend_circular_seam(
                        k,
                        b,
                        self.tan_face(ii)?,
                        side,
                        self.side_at_high(ii)?,
                        tol,
                    )?
                } else {
                    return Err(curved_seam_without_crossing());
                };
                solutions = sharp.global_curve_intersect(k, &ivl, &longer, &search, tol, &none)?;
                if solutions.is_empty() {
                    // the global intersector finding no crossing is no proof that the curve
                    // misses the sharp edge (#15034 rule 5)
                    return Err(stopped(RemovalStop::SeamCrossingNotFound));
                }
                if !linear
                    && solutions
                        .as_slice()
                        .iter()
                        .any(|s| s.solution_type == SolutionType::RangeOfValues)
                {
                    return Err(refused(R::SeamCrossesSharpEdgeTwice));
                }
                *self
                    .side_curves
                    .get_mut(ii)
                    .ok_or_else(|| null("side index"))? = Some(longer);
            }
            // One crossing (a closed curve starting there meets it at both its ends).
            let Some(first) = solutions.get(0) else {
                return Err(defect("the crossings were checked to be there above"));
            };
            let (first_t, first_side_t) = (first.start.parameters[0], first.start.parameters[1]);
            let at = sharp.evaluate_point(k, first_t)?;
            for kk in 1..solutions.len() {
                let Some(s) = solutions.get(kk) else {
                    return Err(defect("a crossing's index is below their count"));
                };
                let other = sharp.evaluate_point(k, s.start.parameters[0])?;
                if other.distance(at) > tol {
                    return Err(refused(R::SeamCrossesSharpEdgeTwice));
                }
            }
            if have_vertex {
                // Both tangent faces have a seam there: they must cross the sharp edge
                // together.
                if at.distance(self.new_vertex) > tol {
                    return Err(refused(R::SeamsCrossApart));
                }
            } else {
                self.new_vertex = at;
                start_at = first_t;
                have_vertex = true;
            }
            *self
                .side_params
                .get_mut(ii)
                .ok_or_else(|| null("side index"))? = first_side_t;
        }
        if !have_vertex {
            self.new_vertex = sharp.evaluate_point(k, ivl.min())?;
        }

        // Start the closed curve at the new vertex: the piece after it, then the piece
        // before it.
        let snap = EFF_ZERO * (1.0 + ivl.max_dimension());
        if start_at > ivl.min() + snap && start_at < ivl.max() - snap {
            let mut before = sharp.clone();
            own(
                bspline_part(&before).map(|_| ()),
                "the sharp curve's B-spline form was checked when it was chosen",
            )?;
            let mut after_ivl = Extent1d::from_min_max(start_at, ivl.max());
            let mut before_ivl = Extent1d::from_min_max(ivl.min(), start_at);
            sharp.trim(k, &mut after_ivl, TrimMode::Notify)?;
            before.trim(k, &mut before_ivl, TrimMode::Notify)?;
            crate::blend::fillet_corner::p3::join_with_gap(
                k,
                &mut sharp,
                true,
                &mut before,
                false,
                Some(tol),
            )?;
        }
        let ivl = sharp.natural_interval();
        for (ii, surf) in supports.iter().enumerate() {
            let natural = surf.natural_uv_domain_with_nurb(k)?;
            for kk in 0..=16u32 {
                let p = sharp.evaluate_point(k, ivl.evaluate(f64::from(kk) / 16.0))?;
                let drop =
                    surf.drop_point::<NoObject>(k, p, &natural, &DropPointOptions::default())?;
                // (a drop held at the domain's boundary succeeds, away from the edge)
                if !drop.success || drop.gap > tol {
                    return Err(stopped(RemovalStop::SharpEdgeDropStopped));
                }
            }
            *self
                .tan_domains
                .get_mut(ii)
                .ok_or_else(|| null("side index"))? =
                Some(super::chain_edit::support_domain(k, surf, &sharp)?);
        }
        self.new_edge_curve = Some(sharp);
        Ok(())
    }

    /// A STEP sphere may end exactly at the fillet rail. Continue its meridian (or
    /// a torus's tube) without moving any of the face's existing UV parameters.
    pub(super) fn extend_circular_support(
        k: &mut Kernel,
        b: &mut Brep,
        side: EdgeId,
        ends: [Option<Point3>; 2],
        tol: f64,
    ) -> Result<()> {
        if !edge::curve(b, side)?.is_some_and(is_circle) {
            return Ok(());
        }
        let edge_uses = b.edge(side)?.edgeuses.clone();
        for f in edge_faces(b, side)? {
            let tol = tol
                .min(crate::topology::face::p2::tolerance(b, f)?)
                .min(edge::tolerance(b, side)?);
            for (at_high, point) in [false, true].into_iter().zip(ends) {
                let Some(point) = point else { continue };
                let surface = face_surface(b, f)?;
                let swap = match surface.kind() {
                    SurfaceKind::Sphere(s) => s.base().swap_uv(),
                    SurfaceKind::Torus(t) => t.base().swap_uv(),
                    _ => break,
                };
                let mut extension = None;
                for &eu in &edge_uses {
                    if eu1::face(b, eu)? != Some(f) {
                        continue;
                    }
                    if let Some(trim) = eu1::uv_trim_curve_pointer(b, eu)? {
                        if let Some(iso) = SeamIso::from_trim(k, surface, trim, tol)? {
                            extension = iso.missing_arc(k, point, at_high, tol)?;
                            break;
                        }
                    }
                }
                let Some((side, distance)) = extension else {
                    continue;
                };
                // Every meridian or tube has the same radius as the one measured at
                // the middle of the domain by the parameter-preserving extender.
                if side.is_u() != swap {
                    return Err(curved_seam_without_crossing());
                }
                let grown = surface.extended_sides_keeping_parameters(
                    k,
                    &[side],
                    Continuity::Natural,
                    distance,
                )?;
                let deviation = grown.source + grown.extension;
                if !deviation.is_finite() || deviation > tol {
                    return Err(stopped(RemovalStop::ExtensionDeviates));
                }
                let SurfaceKind::BSpline(net) = grown.surface.kind() else {
                    return Err(stopped(RemovalStop::GrownSurfaceNotBSpline));
                };
                // Analytic recognition keeps the certified extended net, its knots
                // and its UVs; rebuilding the canonical sphere would change the old UVs.
                let continued = match surface.kind() {
                    SurfaceKind::Sphere(_) => {
                        crate::surface::sphere::Sphere::is_nurb_surface_sphere(k, net, 1.0)?
                            .map(Surface::from)
                    }
                    SurfaceKind::Torus(_) => {
                        crate::surface::torus::Torus::is_nurb_surface_torus(k, net, 1.0)?
                            .map(Surface::from)
                    }
                    _ => None,
                }
                .ok_or_else(|| stopped(RemovalStop::ExtendedSupportNotRecognised))?;
                install_extended_surface(k, b, f, continued)?;
            }
        }
        Ok(())
    }

    /// Lift the seam's affine UV line on its support, keeping the edge's parameter.
    /// Search only beyond the end at the fillet and within the support's natural domain.
    pub(super) fn extend_circular_seam(
        k: &Kernel,
        b: &Brep,
        face: FaceId,
        side: EdgeId,
        at_high: bool,
        tol: f64,
    ) -> Result<(Curve, Extent1d)> {
        let surface = face_surface(b, face)?;
        if !matches!(
            surface.kind(),
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) | SurfaceKind::Cone(_)
        ) {
            return Err(curved_seam_without_crossing());
        }
        let edge_ivl = edge::interval(b, side)?;
        for &eu in &b.edge(side)?.edgeuses {
            if eu1::face(b, eu)? != Some(face) {
                continue;
            }
            let (uv, owner) = eu1::uv_trim_curve(b, eu)?;
            let Some(uv) = uv.filter(|_| owner == Some(eu)) else {
                continue;
            };
            let Some(iso) = SeamIso::from_trim(k, surface, uv, tol)? else {
                continue;
            };
            let varying = iso.curve.natural_interval();
            let ta = iso.edge_parameter(varying.min());
            let tb = iso.edge_parameter(varying.max());
            if !ta.is_finite() || !tb.is_finite() {
                return Err(stopped(RemovalStop::SeamParameterNotFinite));
            }
            let extended = Extent1d::from_min_max(ta, tb);
            let search = if at_high {
                Extent1d::from_raw(edge_ivl.max(), extended.max())
            } else {
                Extent1d::from_raw(extended.min(), edge_ivl.min())
            };
            if search.length() <= 0.0 || !edge_ivl.is_contained_by(&extended, 0.0) {
                continue;
            }
            let mut arc = iso.curve;
            if iso.v1 < iso.v0 {
                arc.reverse_parameterization(k, &varying)?;
            }
            arc.edit_parameterization_exactly(k, &extended)?;
            return Ok((arc, search));
        }
        Err(curved_seam_without_crossing())
    }

    /// `FindSideEdgeExtension(lWhichSide)`: a tangent face's seam at a rail's vertex runs
    /// on to the new vertex, on its own curve (found by `IntersectTangentSurfaces`) and
    /// on its UV trims, each continued along its own line. A UV trim that does not reach
    /// a point of the face's surface at the new vertex fails the removal.
    fn find_side_edge_extension(
        &mut self,
        k: &Kernel,
        b: &Brep,
        which_side: usize,
        surf: &Surface,
    ) -> Result<()> {
        let Some(side) = self.side_edge(which_side) else {
            return Ok(());
        };
        let tol = self.tol_3d;
        let new_t = *self
            .side_params
            .get(which_side)
            .ok_or_else(|| null("side index"))?;

        let at_high = self.side_at_high(which_side)?;
        let circular = self
            .side_curves
            .get_mut(which_side)
            .and_then(Option::as_mut)
            .filter(|arc| is_circle(arc));
        let seam_ivl = if let Some(arc) = circular {
            let old = edge::interval(b, side)?;
            let mut span = if at_high {
                Extent1d::from_min_max(old.min(), new_t)
            } else {
                Extent1d::from_min_max(new_t, old.max())
            };
            let intended = span;
            arc.trim(k, &mut span, TrimMode::Notify)?;
            if span != intended {
                arc.edit_parameterization_exactly(k, &intended)?;
            }
            Some(intended)
        } else {
            None
        };
        let prove_span = if seam_ivl.is_none() && self.opened_chamfer_supports {
            let old = edge::interval(b, side)?;
            let (start, end) = if at_high {
                (old.max(), new_t)
            } else {
                (new_t, old.min())
            };
            (start < end).then(|| Extent1d::from_raw(start, end))
        } else {
            seam_ivl
        };

        let uses = b.edge(side)?.edgeuses.clone();
        let mut pair = 0usize;
        for eu in uses {
            let (uv, owner) = eu1::uv_trim_curve(b, eu)?;
            let Some(uv) = uv else {
                continue;
            };
            if owner != Some(eu) {
                continue;
            }
            if pair > 1 {
                return Err(refused(R::SeamHasMoreThanTwoTrims));
            }
            let extended = if uv.natural_interval().contains_value(new_t, 0.0) {
                if bspline_part(uv).is_none() {
                    return Err(curve_without_net(Some(side), uv));
                }
                uv.clone()
            } else {
                let Some(part) = bspline_part_with_nurb(uv)? else {
                    return Err(curve_without_net(Some(side), uv));
                };
                match part.create_extended_curve(new_t, ContinuityType::CInfinity, true)? {
                    Some(longer) => Curve::from(longer),
                    None => return Err(stopped(RemovalStop::CurveNotExtended)),
                }
            };

            // It must reach the face's surface at the new vertex.
            let uv_at = extended.evaluate_point(k, new_t)?;
            let at = surf.evaluate_point(k, Point2::new(uv_at.x, uv_at.y))?;
            if at.distance(self.new_vertex) > tol {
                return Err(refused(R::SeamTrimMissesNewVertex));
            }
            if let Some(span) = prove_span {
                // Check the continuation, or the whole seam when its arc was rebuilt.
                let curve = match self.side_curves.get(which_side).and_then(Option::as_ref) {
                    Some(curve) => curve,
                    None => edge_curve(b, side)?,
                };
                let seam_tol = tol.min(edge::tolerance(b, side)?);
                k.check_cancelled(OP)?;
                certified_lift(k, surf, &extended, curve, span, seam_tol)?;
            }
            let slot = self
                .side_uvs
                .get_mut(which_side)
                .and_then(|s| s.get_mut(pair))
                .ok_or_else(|| null("side index"))?;
            *slot = Some(extended);
            *self
                .side_uv_owners
                .get_mut(which_side)
                .and_then(|s| s.get_mut(pair))
                .ok_or_else(|| null("side index"))? = Some(eu);
            pair += 1;
        }
        if pair == 0 {
            return Err(refused(R::SeamHasNoOwnTrim));
        }
        Ok(())
    }

    /// Not upstream (T-7756): with the fillet gone, each split rail's pieces meet alone at
    /// their join vertex; they become one closed edge there, the rail.
    fn join_split_rails(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        for ii in 0..2 {
            let Some(split) = self.splits.get_mut(ii).and_then(Option::take) else {
                continue;
            };
            let rail = self.rail(ii)?;
            crate::topology::brep::p5::remove_topological_joins_between_curves(
                k,
                b,
                &[split.join],
            )?;
            b.refresh_cached_topology();
            let joined = [rail, split.piece]
                .into_iter()
                .filter(|&e| b.edge(e).is_ok())
                .collect::<Vec<_>>();
            let [joined] = joined.as_slice() else {
                return Err(stopped(RemovalStop::SplitRailNotJoined));
            };
            if b.vertex(split.join).is_ok() || !edge::is_closed(b, *joined)? {
                return Err(stopped(RemovalStop::SplitRailNotJoined));
            }
            *self.rails.get_mut(ii).ok_or_else(|| null("rail index"))? = Some(*joined);
        }
        Ok(())
    }

    /// `DoRemoval`: the fillet goes, its rails become the sharp edge.
    #[allow(clippy::too_many_lines)]
    fn do_removal(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        if let Some(consumed) = self.consumed {
            return self.do_removal_taking_band(k, b, consumed);
        }
        let new_edge_curve = own(
            self.new_edge_curve.take(),
            "the sharp curve is made before the ring is removed",
        )?;
        with_kernel_callbacks(k, b, |_k, b, env| {
            let this = Some(NotifyArg::Object(brep_p2::brep_ref(b)));
            brep_p2::notify(b, env, None, NotifyOperation::PreEdit, [this, None, None])
        })?;

        // The fillet goes; its seam (a wire edge then) with it.
        let face_to_delete = own(
            self.face_to_delete.take(),
            "the face to delete is set when the removal is made",
        )?;
        with_kernel_callbacks(k, b, |k, b, env| {
            brep_p3::delete_face(
                k,
                b,
                env,
                &mut Marks::default(),
                face_to_delete,
                DeleteFaceOptions {
                    delete_edges_vertices: true,
                    do_region_nesting: false,
                    region_to_keep: None,
                },
            )
        })?;
        self.seam = None;
        self.join_split_rails(k, b)?;
        if let Some((face, cylinder)) = self.continued_cylinder.take() {
            install_extended_surface(k, b, face, *cylinder)?;
        }

        // The tangent faces' seams run on to the new vertex.
        for ii in 0..2 {
            let Some(side) = self.side_edge(ii) else {
                continue;
            };
            let side_param = *self.side_params.get(ii).ok_or_else(|| null("side index"))?;
            let mut side_ivl = edge::interval(b, side)?;
            // (statuses ignored)
            if self.side_at_high(ii)? {
                ignore_status(side_ivl.set_min_max(side_ivl.min(), side_param))?;
            } else {
                ignore_status(side_ivl.set_min_max(side_param, side_ivl.max()))?;
            }
            if let Some(curve) = self.side_curves.get_mut(ii).and_then(Option::take) {
                // Its curve continued (the old part keeps its parameters); its UV trims
                // go with the old curve and are replaced below.
                install_curve(k, b, side, Some(curve))?;
            }
            edge::set_interval(b, side, &side_ivl)?;
            for jj in 0..2 {
                let owner = self
                    .side_uv_owners
                    .get(ii)
                    .and_then(|s| s.get(jj))
                    .copied()
                    .flatten();
                let Some(owner) = owner else {
                    continue;
                };
                let uv = self
                    .side_uvs
                    .get_mut(ii)
                    .and_then(|s| s.get_mut(jj))
                    .and_then(Option::take);
                let arg = match uv {
                    Some(c) => UvTrimCurveArg::New(Box::new(c)),
                    None => UvTrimCurveArg::Null,
                };
                // (status ignored)
                ignore_status(eu1::set_uv_trim_curve(b, owner, arg, 0.0, true, None))?;
            }
        }

        // Both vertices to the new one, both rails onto the sharp edge's curve.
        let (v0, v1) = (self.vertex(0)?, self.vertex(1)?);
        // (statuses ignored)
        ignore_status(set_vertex_point(k, b, v0, self.new_vertex))?;
        ignore_status(set_vertex_point(k, b, v1, self.new_vertex))?;

        let survive_edge = self.rail(0)?;
        let delete_edge = self.rail(1)?;
        let orient = self.runs_with(k, b, survive_edge, delete_edge)?;

        let new_ivl = new_edge_curve.natural_interval();
        // deletes the rail's curve and UV trims
        install_curve(k, b, survive_edge, Some(new_edge_curve))?;
        edge::set_interval(b, survive_edge, &new_ivl)?;
        install_curve(k, b, delete_edge, None)?;
        edge::set_interval(b, delete_edge, &new_ivl)?;

        // The vertex with a seam on it survives (a seam's end is that vertex).
        let (survive_vtx, delete_vtx) =
            if self.side_edges[0].is_some() || self.side_edges[1].is_none() {
                (v0, v1)
            } else {
                (v1, v0)
            };
        crate::topology::brep::p5::glue_vertices(k, b, Some(survive_vtx), Some(delete_vtx), None)?;
        self.vertices = [Some(survive_vtx); 2];

        with_kernel_callbacks(k, b, |k, b, env| {
            glue_edges(k, b, env, survive_edge, orient, 0.0, delete_edge)
        })?;
        self.rails[1] = Some(survive_edge);

        // UV trims of the sharp edge on both tangent faces, and their domains to take
        // them in.
        // (nothing above writes the tangent faces' domains)
        let mut kept = [Extent2d::default(); 2];
        for (ii, domain) in kept.iter_mut().enumerate() {
            *domain = crate::topology::face::p2::uv_domain(b, self.tan_face(ii)?)?;
        }
        for ii in 0..2 {
            if let Some(domain) = self.tan_domains.get(ii).copied().flatten() {
                super::chain_edit::include_trim(k, b, self.tan_face(ii)?, domain)?;
            }
        }
        let rail_tol = edge::tolerance(b, survive_edge)?;
        let uses = b.edge(survive_edge)?.edgeuses.clone();
        for &eu in &uses {
            get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
            if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                return Err(uv_trim_not_made(eu));
            }
        }
        // A trim widens its edge to twice its distance from the face.
        if edge::tolerance(b, survive_edge)? > max2(rail_tol, self.tol_3d) {
            return Err(stopped(RemovalStop::SharpEdgeOffItsFaces));
        }
        for ii in 0..2 {
            let face = self.tan_face(ii)?;
            let eu = have(
                edge::edgeuse_of_face(b, survive_edge, Some(face))?,
                RemovalInput::EdgeUseOnFace,
            )?;
            let Some(uv) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Err(uv_trim_not_made(eu));
            };
            if self.opened_chamfer_supports {
                k.check_cancelled(OP)?;
                certified_lift(
                    k,
                    face_surface(b, face)?,
                    uv,
                    edge_curve(b, survive_edge)?,
                    edge::interval(b, survive_edge)?,
                    rail_tol.min(self.tol_3d),
                )?;
            }
            let bounds = uv
                .certified_bounding_box(k, &uv.natural_interval())?
                .ok_or_else(|| stopped(RemovalStop::NoCertifiedBox))?;
            // The grown domains were windows to make the trims in: each face keeps its own
            // and its trim's.
            for (jj, domain) in kept.iter_mut().enumerate() {
                if self.tan_face(jj)? == face {
                    *domain = domain.union(&Extent2d::from_extent3d(&bounds));
                }
            }
        }
        for (ii, domain) in kept.iter().enumerate() {
            crate::topology::face::p2::set_uv_domain(b, self.tan_face(ii)?, domain)?;
        }
        Ok(())
    }
}

/// `pEdge->SetCurve(pCurve, TRUE)` (deleting the old curve and the edge uses' UV trim
/// curves; status ignored), then `pCurve->SetOwner(pEdge)`: owned under the edge's
/// [`Brep::owner_identity`] as `SetCurve` left it, what the check compares.
fn install_curve(k: &mut Kernel, b: &mut Brep, e: EdgeId, curve: Option<Curve>) -> Result<()> {
    with_kernel_callbacks(k, b, |_k, b, env| {
        let options = SetCurveOptions {
            delete_old_curve: true,
            ..SetCurveOptions::default()
        };
        ignore_status(edge::set_curve(b, e, curve, options, env, [None, None]))?;
        own_edge_curve(b, e)
    })
}

/// Not upstream (`SmBrep::JoinShellsAtVertex`, the fork's 52bfef0, removed again by
/// 661f79c): the shells of each region that `v` is in become one (their faces were
/// joined at it: `GlueVertices` joins one region's pair only).
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without a vertex or for a shell without region; `SM_ERR` when
/// editing is disabled; those of the shell edits.
pub fn join_shells_at_vertex(k: &mut Kernel, b: &mut Brep, v: Option<VertexId>) -> Result<()> {
    let Some(v) = v else {
        return Err(stopped(RemovalStop::VertexNotGiven));
    };
    if !b.editing_enabled() {
        return Err(editing_disabled());
    }

    let mut shells: Vec<Option<crate::topology::ShellId>> =
        vertex::shells(b, v)?.into_iter().map(Some).collect();
    for ii in 0..shells.len() {
        for jj in ii + 1..shells.len() {
            let (Some(keep), Some(join)) = (
                shells.get(ii).copied().flatten(),
                shells.get(jj).copied().flatten(),
            ) else {
                continue;
            };
            if keep == join || b.shell(keep)?.region != b.shell(join)?.region {
                continue;
            }
            let wires: Vec<Option<EdgeId>> = shell::wire_edges(k, b, join)?
                .into_iter()
                .map(Some)
                .collect();
            shell::transfer_children(k, b, join, keep, Some(&wires))?;
            let region = have(b.shell(join)?.region, RemovalInput::ShellRegion)?;
            shell::region_remove_shell(b, region, join)?;
            with_kernel_callbacks(k, b, |k, b, env| shell::destroy(k, b, join, env))?;
            if let Some(slot) = shells.get_mut(jj) {
                *slot = None;
            }
        }
    }
    Ok(())
}

/// A curved seam with no crossing and no proved continuation: a named stop. The global
/// intersector finding no crossing proves nothing about the seam stopping short, so nothing
/// is proved inexact either (#15034 rule 5).
#[track_caller]
fn curved_seam_without_crossing() -> SolidError {
    stopped(RemovalStop::SeamContinuationNotFound)
}

/// The edge use `eu`'s UV trim curve is not made ([`RemovalStop::UvTrimNotMade`] at the
/// edge use, `SM_ERR_NULL_POINTER`).
#[track_caller]
fn uv_trim_not_made(eu: EdgeuseId) -> SolidError {
    Failure::new(OP, BlendFailure::RemovalStopped(RemovalStop::UvTrimNotMade))
        .at(EntityRef::Edgeuse(eu))
        .into_error()
}

/// Why no candidate curve is the sharp edge: a named stop when a drop onto a candidate
/// stopped (`undecided`), which proves nothing about it (#15034 rule 5); otherwise
/// [`R::TangentSurfacesDoNotMeet`]: the surfaces don't meet near the fillet within their
/// domains, so the sharp edge would lie on a continuation of one of them.
#[track_caller]
fn no_sharp_curve(undecided: bool) -> SolidError {
    if undecided {
        stopped(RemovalStop::SharpCurveNotDecided)
    } else {
        refused(R::TangentSurfacesDoNotMeet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drop onto a candidate curve that stopped proves nothing: no sharp curve is then a
    /// named stop, never the refusal (#15034 rule 5).
    #[test]
    fn no_sharp_curve_is_refused_only_when_every_drop_converged() {
        let undecided = no_sharp_curve(true);
        assert_eq!(
            undecided.blend_failure(),
            Some(&BlendFailure::RemovalStopped(
                RemovalStop::SharpCurveNotDecided
            ))
        );
        assert!(!undecided.is_defect() && !undecided.is_refusal());
        let refused = no_sharp_curve(false);
        assert_eq!(
            refused.blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::TangentSurfacesDoNotMeet))
        );
        assert!(refused.is_refusal() && !refused.is_defect());
        assert_eq!(undecided.upstream_status(), refused.upstream_status());
    }

    /// A curved seam with no crossing found is not proved to stop short of the sharp edge:
    /// a named stop, never a refusal.
    #[test]
    fn a_curved_seam_without_a_crossing_is_a_named_stop() {
        let e = curved_seam_without_crossing();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::RemovalStopped(
                RemovalStop::SeamContinuationNotFound
            ))
        );
        assert!(!e.is_defect() && !e.is_refusal());
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// A removal whose face is already gone (an earlier call of the same removal took it)
    /// names the missing face to delete, as upstream's `NER` (`SM_ERR_NULL_POINTER`): the
    /// public `remove_face` reaches it, so it is not a defect.
    #[test]
    fn a_removal_without_its_face_names_it() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let mut removal = RingFilletRemoval::new(FaceId::from_index(0), 1e-6);
        removal.face_to_delete = None;
        let e = removal.collect_ring_topology(&k, &mut b).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::RemovalInputMissing(
                RemovalInput::FaceToDelete
            ))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        assert!(!e.is_defect() && !e.is_refusal());
    }

    /// A cylinder (radius 5, height 10) without UV trim curves, its kernel and its wall.
    fn trimless_cylinder() -> (Kernel, Brep, FaceId) {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0)
                .unwrap();
        let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
        for eu in uses {
            let rec = b.edgeuse_mut(eu).unwrap();
            rec.uv_trim_curve = None;
            rec.drop_curve_fail = None;
        }
        let wall = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = crate::topology::face::p2::surface(&b, f).unwrap().unwrap();
                !s.is_kind_of(Plane::TYPE).unwrap()
            })
            .unwrap();
        b.set_editing_enabled(true);
        (k, b, wall)
    }

    fn trimmed_uses(b: &Brep) -> Vec<EdgeuseId> {
        b.edgeuses()
            .ids()
            .filter(|&eu| b.edgeuse(eu).unwrap().uv_trim_curve.is_some())
            .collect()
    }

    /// The cylinder's wall is bounded as a ring chamfer (asking makes UV trim curves on the
    /// B-rep asked), and the ring removal refuses it for its neighbours.
    #[test]
    fn a_cylinders_wall_is_bounded_as_a_ring_chamfer_but_has_no_coaxial_neighbours() {
        let (k, b, wall) = trimless_cylinder();
        assert!(trimmed_uses(&b).is_empty());
        let mut asked = b.clone_standing_for_self().unwrap();
        assert!(!RingFilletRemoval::is_ring(&k, &mut asked, Some(wall), TANGENCY_TOL_DEG).unwrap());
        assert!(
            RingFilletRemoval::bounded_as_ring(&k, &mut asked, Some(wall), RingRails::Chamfer)
                .unwrap()
        );
        assert!(!trimmed_uses(&asked).is_empty());

        let mut asked = b.clone_standing_for_self().unwrap();
        let mut removal = RingFilletRemoval::new(wall, 1e-6).for_rails(RingRails::Chamfer);
        let refusal = removal.plan(&k, &mut asked).unwrap_err();
        assert_eq!(
            refusal.blend_failure(),
            Some(&BlendFailure::RemovalRefused(
                R::ChamferNeighboursNotCoaxial
            ))
        );
        assert!(!trimmed_uses(&asked).is_empty());

        // decided on the copy: no plan, and the B-rep the copy stands for is not touched
        let mut scratch = b.clone_standing_for_self().unwrap();
        let planned = RingFilletRemoval::planned_chamfer(&k, &mut scratch, wall, 1e-6).unwrap();
        assert!(planned.is_none());
        assert!(trimmed_uses(&b).is_empty());
    }

    #[test]
    fn a_refused_direct_ring_chamfer_does_not_add_planning_trims() {
        let (mut k, mut b, wall) = trimless_cylinder();
        let faces = b.face_list().to_vec();
        let edges = b.edge_list().to_vec();
        let vertices = b.vertex_list().to_vec();
        let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
        let mut removal = RingFilletRemoval::new(wall, 1e-6).for_rails(RingRails::Chamfer);
        let refusal = removal.remove_face(&mut k, &mut b).unwrap_err();
        assert_eq!(
            refusal.blend_failure(),
            Some(&BlendFailure::RemovalRefused(
                R::ChamferNeighboursNotCoaxial
            ))
        );
        assert_eq!(b.face_list(), faces);
        assert_eq!(b.edge_list(), edges);
        assert_eq!(b.vertex_list(), vertices);
        assert_eq!(
            crate::topology::brep::p1::shells(&mut k, &b, None).unwrap(),
            shells
        );
        assert!(trimmed_uses(&b).is_empty());
    }

    /// As `nurb_fillet.smb` face 7: closed rails, not tangent, no ring chamfer. It gets the
    /// four-sided removal's refusal and UV trim curves, none made by the ring test.
    #[test]
    fn a_closed_face_that_is_no_ring_chamfer_is_refused_as_the_four_sided_removal_refuses_it() {
        let (mut k4, mut four_sided, wall4) = trimless_cylinder();
        let tol = crate::topology::face::p2::tolerance(&four_sided, wall4).unwrap();
        let expected = crate::blend::fillet_removal::FilletRemoval::new(wall4, tol)
            .remove_face(&mut k4, &mut four_sided)
            .unwrap_err();
        four_sided.refresh_cached_topology();

        let (mut k, mut b, wall) = trimless_cylinder();
        assert_eq!(wall, wall4);
        let refusal = crate::blend::fillet_removal::delete_fillet_face(&mut k, &mut b, wall, None)
            .unwrap_err();

        assert!(refusal.is_refusal() && !refusal.is_defect());
        assert_eq!(refusal.blend_failure(), expected.blend_failure());
        assert_ne!(
            refusal.blend_failure(),
            Some(&BlendFailure::RemovalRefused(
                R::ChamferNeighboursNotCoaxial
            ))
        );
        assert_eq!(trimmed_uses(&b), trimmed_uses(&four_sided));
        let count = |b: &Brep| {
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
            )
        };
        assert_eq!(count(&b), count(&four_sided));
    }

    /// A cylinder (r 20) intersected with a cone (r 66 at z 0 to r 11 at z 15), and the cone's
    /// face: a ring chamfer (9.3 wide), apex `(20, 15)`, whose top (r 11) does not reach the
    /// apex circle.
    fn boss_with_a_chamfer_past_its_top() -> (Kernel, Brep, FaceId) {
        let mut k = Kernel::default();
        let cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 20.0, 20.0)
                .unwrap();
        let cone =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 66.0, 11.0, 15.0)
                .unwrap();
        let mut b = crate::boolean::api_brep::boolean_intersection(&mut k, cylinder, cone).unwrap();
        let chamfer = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = crate::topology::face::p2::surface(&b, f).unwrap().unwrap();
                let top = crate::topology::face::p4::edges(&b, f, None, false, None)
                    .unwrap()
                    .into_iter()
                    .filter_map(|e| edge::start_vertex(&b, e).unwrap())
                    .any(|v| (vertex::point(&b, v).unwrap().z - 15.0).abs() < 1e-6);
                top && !s.is_kind_of(Plane::TYPE).unwrap()
            })
            .unwrap();
        b.set_editing_enabled(true);
        (k, b, chamfer)
    }

    /// The chamfer's retained supports meet beyond their trimmed domains at r 20, z 15.
    #[test]
    fn a_ring_chamfer_continues_its_supports_to_the_sharp_circle() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};

        // premises: a ring chamfer, apex (20, 15); the four-sided removal refuses it otherwise
        let (k, b, chamfer) = boss_with_a_chamfer_past_its_top();
        let tol = crate::topology::face::p2::tolerance(&b, chamfer).unwrap();
        let mut asked = b.clone_standing_for_self().unwrap();
        let classified = RingFilletRemoval::ring_chamfer(&k, &mut asked, chamfer, tol)
            .unwrap()
            .unwrap();
        let [r, z] = classified.apex.unwrap();
        assert!(
            (r - 20.0).abs() < 1e-9 && (z - 15.0).abs() < 1e-9,
            "{r} {z}"
        );
        let (mut k4, mut four_sided, chamfer4) = boss_with_a_chamfer_past_its_top();
        assert_eq!(chamfer, chamfer4);
        let four_sided_refusal = crate::blend::fillet_removal::FilletRemoval::new(chamfer4, tol)
            .remove_face(&mut k4, &mut four_sided)
            .unwrap_err();
        assert!(four_sided_refusal.is_refusal());
        assert_ne!(
            four_sided_refusal.blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::TangentSurfacesDoNotMeet))
        );

        let (mut k, mut b, chamfer) = boss_with_a_chamfer_past_its_top();
        crate::blend::fillet_removal::delete_fillet_face(&mut k, &mut b, chamfer, None).unwrap();
        // The native B-rep also has the oppositely oriented shell of the infinite region.
        let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
        assert_eq!(shells.len(), 2);
        let material_shells: Vec<_> = shells
            .into_iter()
            .filter(|&id| shell::shell_region(&b, id).unwrap() != b.infinite_region())
            .collect();
        assert_eq!(
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
                material_shells.len(),
            ),
            (3, 3, 2, 1)
        );
        let shell = b.shell(material_shells[0]).unwrap();
        assert_eq!(shell.get_faceuses().unwrap().len(), 3);
        assert!(shell.is_closed(&b, material_shells[0]).unwrap());
        let mates = shell.mated_shells(&mut k, &b).unwrap();
        assert_eq!(mates.len(), 1);
        assert_eq!(
            shell::shell_region(&b, mates[0]).unwrap(),
            b.infinite_region()
        );
        let cylinders = b.face_list().iter().filter(|&&face| {
            matches!(face_surface(&b, face).unwrap().kind(), SurfaceKind::Cone(c) if c.is_cylinder_class())
        });
        assert_eq!(cylinders.count(), 1);
        let attrs = PropertyAttributes {
            store: &AttributeStore::default(),
            key_of: &|_| ObjectKey(0),
        };
        let measured = brep_volume(&k, &mut b, 1e-8, &attrs).unwrap();
        let expected = 20.0 * 20.0 * 15.0 * PI;
        assert!(
            (measured - expected).abs() < 1e-5,
            "{measured} vs {expected}"
        );
    }

    #[test]
    fn cancelling_a_planned_ring_chamfer_keeps_the_input_topology() {
        let (mut k, mut b, chamfer) = boss_with_a_chamfer_past_its_top();
        let tol = crate::topology::face::p2::tolerance(&b, chamfer).unwrap();
        let mut scratch = b.clone_standing_for_self().unwrap();
        let plan = RingFilletRemoval::planned_chamfer(&k, &mut scratch, chamfer, tol)
            .unwrap()
            .unwrap();
        assert!(plan.0.opened_chamfer_supports);
        let faces = b.face_list().to_vec();
        let edges = b.edge_list().to_vec();
        let trims = trimmed_uses(&b);
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        assert!(matches!(
            plan.remove(&mut k, &mut b),
            Err(SolidError::Cancelled { .. })
        ));
        assert_eq!(b.face_list(), faces);
        assert_eq!(b.edge_list(), edges);
        assert_eq!(trimmed_uses(&b), trims);
    }

    #[test]
    fn a_direct_ring_chamfer_removal_only_publishes_committed_edits() {
        use crate::geom::context::NotifyCallback;
        use crate::geom::object::ObjectRef;
        use crate::kernel::CancelToken;
        use crate::topology::brep::p3::{notify_serial, topology_ref};
        use crate::topology::topology::TrackTopologyChanges;
        use crate::topology::BrepId;
        use std::sync::{Arc, Mutex};

        #[derive(Debug)]
        struct Observer(Arc<Mutex<Vec<NotifyOperation>>>);
        impl NotifyCallback for Observer {
            fn execute(
                &mut self,
                operation: NotifyOperation,
                _caller: ObjectRef,
                _first: Option<ObjectRef>,
                _second: Option<ObjectRef>,
                _third: Option<ObjectRef>,
            ) -> Result<()> {
                self.0.lock().unwrap().push(operation);
                Ok(())
            }
        }

        // Cancel at the last poll of the same removal, after it has started editing.
        // Count on a successful run so the test needs no fixed number of solver steps.
        let mut budget = u64::MAX;
        for commit in [true, false] {
            let (mut k, mut b, chamfer) = boss_with_a_chamfer_past_its_top();
            let tol = crate::topology::face::p2::tolerance(&b, chamfer).unwrap();
            let faces = b.face_list().to_vec();
            let edges = b.edge_list().to_vec();
            let vertices = b.vertex_list().to_vec();
            let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
            let trims = trimmed_uses(&b);
            let serial = notify_serial(&mut k.context, &mut b).unwrap();
            let tracker = TrackTopologyChanges::new(
                Some(BrepId::from_index(0)),
                1,
                true,
                Some(&mut k.context),
            );
            let events = Arc::new(Mutex::new(Vec::new()));
            k.context
                .set_user_notify_callback(Some(Box::new(Observer(events.clone()))));
            let token = CancelToken::after_polls(budget);
            k.set_cancel_token(token.clone());

            let mut removal = RingFilletRemoval::new(chamfer, tol).for_rails(RingRails::Chamfer);
            let result = removal.remove_face(&mut k, &mut b);
            if commit {
                result.unwrap();
                assert!(removal.opened_chamfer_supports);
                assert_eq!(
                    (
                        b.face_list().len(),
                        b.edge_list().len(),
                        b.vertex_list().len(),
                    ),
                    (3, 3, 2)
                );
                let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
                assert_eq!(shells.len(), 2);
                for id in shells {
                    assert!(b.shell(id).unwrap().is_closed(&b, id).unwrap());
                }
                let sharp = removal.sharp_edge().unwrap();
                let vertex = edge::start_vertex(&b, sharp).unwrap().unwrap();
                let point = vertex::point(&b, vertex).unwrap();
                assert!((Vec3::new(point.x, point.y, 0.0).length() - 20.0).abs() <= tol);
                assert!((point.z - 15.0).abs() <= tol);
                assert!(tracker
                    .rm_list()
                    .contains(&topology_ref(serial, EntityRef::Face(chamfer)).key));
                assert!(events.lock().unwrap().contains(&NotifyOperation::PreEdit));
                budget = token.polls().unwrap();
            } else {
                assert!(
                    matches!(result, Err(SolidError::Cancelled { .. })),
                    "{result:?}"
                );
                assert_eq!(b.face_list(), faces);
                assert_eq!(b.edge_list(), edges);
                assert_eq!(b.vertex_list(), vertices);
                assert_eq!(
                    crate::topology::brep::p1::shells(&mut k, &b, None).unwrap(),
                    shells
                );
                assert_eq!(trimmed_uses(&b), trims);
                assert!(tracker.lists().notify_events.is_empty());
                assert!(events.lock().unwrap().is_empty());
            }
        }
    }

    /// A plate (r 20, z 0 to 10) with a drafted hole (r 3 at z -1 to r 3.2 at z 11) countersunk
    /// along `r = z - 1`: the wall (4.1 long) is shorter than the countersink and the bottom.
    fn countersunk_hole() -> (Kernel, Brep) {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_cone, create_cylinder};
        let mut k = Kernel::default();
        let plate = create_cylinder(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
        let pin = create_cone(&mut k, Point3::new(0.0, 0.0, -1.0), 3.0, 3.2, 12.0).unwrap();
        let sink = create_cone(&mut k, Point3::new(0.0, 0.0, 3.0), 2.0, 10.0, 8.0).unwrap();
        let holed = boolean_difference(&mut k, plate, pin).unwrap();
        let mut b = boolean_difference(&mut k, holed, sink).unwrap();
        b.set_editing_enabled(true);
        (k, b)
    }

    /// A plate (r 20, top at z 6.5) under a drafted boss (r 5.4 at z 0, 5 at z 20) whose top
    /// is chamfered along `r = 7 - 2 (z - 6)`: the wall (0.4 long) is shorter than the chamfer
    /// and the plate's top.
    fn chamfered_boss_on_a_plate() -> (Kernel, Brep) {
        use crate::boolean::api_brep::{boolean_intersection, boolean_union};
        use crate::primitive::api_primitives::{create_cone, create_cylinder};
        let mut k = Kernel::default();
        let post = create_cone(&mut k, Point3::ZERO, 5.4, 5.0, 20.0).unwrap();
        let top = create_cone(&mut k, Point3::new(0.0, 0.0, 6.0), 7.0, 1.0, 3.0).unwrap();
        let boss = boolean_intersection(&mut k, post, top).unwrap();
        let plate = create_cylinder(&mut k, Point3::new(0.0, 0.0, 2.0), 20.0, 4.5).unwrap();
        let mut b = boolean_union(&mut k, plate, boss).unwrap();
        b.set_editing_enabled(true);
        (k, b)
    }

    fn drafted_wall(b: &Brep) -> FaceId {
        let walls: Vec<FaceId> = crate::topology::brep::p1::faces(b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| match face_surface(b, f).unwrap().kind() {
                SurfaceKind::Cone(c) => {
                    let lean = c.canonical().semi_angle_deg.abs();
                    lean > 0.1 && lean < 5.0
                }
                _ => false,
            })
            .collect();
        assert_eq!(walls.len(), 1, "{walls:?}");
        walls[0]
    }

    /// `fixture`'s drafted wall has closed rails that are not tangent, between coaxial
    /// neighbours wider than it, and is no ring chamfer: refused as the four-sided removal
    /// refuses it, the B-rep left as it was.
    fn refused_as_the_four_sided_removal_refuses_it(fixture: fn() -> (Kernel, Brep)) {
        use crate::blend::fillet_removal::{delete_fillet_face, FilletRemoval};
        let (k, b) = fixture();
        let wall = drafted_wall(&b);
        let tol = crate::topology::face::p2::tolerance(&b, wall).unwrap();
        let mut asked = b.clone_standing_for_self().unwrap();
        assert!(
            RingFilletRemoval::bounded_as_ring(&k, &mut asked, Some(wall), RingRails::Chamfer)
                .unwrap()
        );
        let axis = z_axis();
        let rails = profile_rails(&k, &mut asked, wall, &axis).unwrap();
        assert!(shorter_than_neighbours(&k, &asked, &rails, &axis, tol).unwrap());
        let classified = RingFilletRemoval::ring_chamfer(&k, &mut asked, wall, tol).unwrap();
        assert!(classified.is_none());
        let mut direct = RingFilletRemoval::new(wall, tol).for_rails(RingRails::Chamfer);
        assert_eq!(
            direct.plan(&k, &mut asked).unwrap_err().blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::NotARing))
        );

        let (mut k4, mut four_sided) = fixture();
        let expected = FilletRemoval::new(wall, tol)
            .remove_face(&mut k4, &mut four_sided)
            .unwrap_err();
        let (mut k, mut b) = fixture();
        let count = |b: &Brep| {
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
            )
        };
        let before = count(&b);
        let refusal = delete_fillet_face(&mut k, &mut b, wall, None).unwrap_err();
        assert_eq!(refusal.blend_failure(), expected.blend_failure());
        assert_eq!(refusal.kind(), crate::error::ErrorKind::NotARemovableFillet);
        assert_eq!(count(&b), before);
    }

    /// The apex `(-1, 0)` of the hole's wall is across the axis.
    #[test]
    fn a_hole_wall_under_a_chamfer_is_no_ring_chamfer() {
        refused_as_the_four_sided_removal_refuses_it(countersunk_hole);
    }

    /// The apex of the boss's wall, where the chamfer's cone meets z 6.5, is within the
    /// plate's top.
    #[test]
    fn a_boss_wall_under_a_chamfer_is_no_ring_chamfer() {
        refused_as_the_four_sided_removal_refuses_it(chamfered_boss_on_a_plate);
    }

    /// A ridge between the cones `r = 10 - z` and `r = z + 2`, flat at z 3.5: the flat is a
    /// plane bevel (5.5 to 6.5), a ring chamfer with apex `(6, 4)`; taken off, the ridge is sharp.
    #[test]
    fn a_plane_bevel_on_a_ridge_is_a_ring_chamfer() {
        use crate::boolean::api_brep::{boolean_difference, boolean_intersection};
        use crate::primitive::api_primitives::{create_cone, create_cylinder};
        let mut k = Kernel::default();
        let outer = create_cone(&mut k, Point3::ZERO, 10.0, 6.0, 4.0).unwrap();
        let inner = create_cone(&mut k, Point3::new(0.0, 0.0, -1.0), 1.0, 7.0, 6.0).unwrap();
        let slab = create_cylinder(&mut k, Point3::new(0.0, 0.0, -2.0), 20.0, 5.5).unwrap();
        let ridge = boolean_difference(&mut k, outer, inner).unwrap();
        let mut b = boolean_intersection(&mut k, ridge, slab).unwrap();
        b.set_editing_enabled(true);
        let flat = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let top = crate::topology::face::p4::edges(&b, f, None, false, None)
                    .unwrap()
                    .into_iter()
                    .filter_map(|e| edge::start_vertex(&b, e).unwrap())
                    .all(|v| (vertex::point(&b, v).unwrap().z - 3.5).abs() < 1e-6);
                top && face_surface(&b, f)
                    .unwrap()
                    .is_kind_of(Plane::TYPE)
                    .unwrap()
            })
            .unwrap();
        let tol = crate::topology::face::p2::tolerance(&b, flat).unwrap();
        let mut asked = b.clone_standing_for_self().unwrap();
        let classified = RingFilletRemoval::ring_chamfer(&k, &mut asked, flat, tol)
            .unwrap()
            .unwrap();
        let [r, z] = classified.apex.unwrap();
        assert!((r - 6.0).abs() < 1e-9 && (z - 4.0).abs() < 1e-9, "{r} {z}");
        let faces = b.face_list().len();
        assert!(widest_edge_tolerance(&b) <= tol);
        crate::blend::fillet_removal::delete_fillet_face(&mut k, &mut b, flat, None).unwrap();
        assert_eq!(b.face_list().len(), faces - 1);
        let after = widest_edge_tolerance(&b);
        assert!(after <= tol, "{after} {tol}");
    }

    /// A dovetail post (the cone `r = 4 + z / 2` under z 4) whose top edge is cut back to a
    /// cylinder (r 5.5), and the cylinder.
    fn dovetail_with_a_cylinder_bevel() -> (Kernel, Brep, FaceId) {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::primitive::api_primitives::{create_cone, create_cylinder};
        let mut k = Kernel::default();
        let flared = create_cone(&mut k, Point3::ZERO, 4.0, 8.0, 8.0).unwrap();
        let slab = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 20.0, 5.0).unwrap();
        let rod = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 5.5, 9.0).unwrap();
        let post = boolean_intersection(&mut k, flared, slab).unwrap();
        let mut b = boolean_intersection(&mut k, post, rod).unwrap();
        b.set_editing_enabled(true);
        let bevel = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| match face_surface(&b, f).unwrap().kind() {
                SurfaceKind::Cone(c) => c.canonical().radius == 5.5 && c.is_cylinder(),
                _ => false,
            })
            .unwrap();
        (k, b, bevel)
    }

    /// The dovetail's cylinder bevel and the cone under it are each chamfer-like, and a
    /// cylinder beside a cone is taken for the wall: Delete Face leaves it to the four-sided
    /// removal's refusal. The ring removal asked for it takes it off, apex `(6, 4)`, and the
    /// sharp edge lies on both faces though each stopped at the bevel.
    #[test]
    fn a_cylinder_bevel_on_a_dovetail_edge_is_taken_off_only_by_the_ring_removal_itself() {
        let (k, b, bevel) = dovetail_with_a_cylinder_bevel();
        let tol = crate::topology::face::p2::tolerance(&b, bevel).unwrap();
        let mut asked = b.clone_standing_for_self().unwrap();
        let classified = RingFilletRemoval::ring_chamfer(&k, &mut asked, bevel, tol).unwrap();
        assert!(classified.is_none());
        let (mut k, mut b, bevel) = dovetail_with_a_cylinder_bevel();
        let faces = b.face_list().len();
        let refusal = crate::blend::fillet_removal::delete_fillet_face(&mut k, &mut b, bevel, None)
            .unwrap_err();
        assert_eq!(refusal.kind(), crate::error::ErrorKind::NotARemovableFillet);
        assert_eq!(b.face_list().len(), faces);

        assert!(widest_edge_tolerance(&b) <= tol);
        let mut removal = RingFilletRemoval::new(bevel, tol).for_rails(RingRails::Chamfer);
        let old: Vec<(FaceId, Extent2d)> = b
            .face_list()
            .iter()
            .map(|&f| (f, crate::topology::face::p2::uv_domain(&b, f).unwrap()))
            .collect();
        removal.remove_face(&mut k, &mut b).unwrap();
        b.refresh_cached_topology();
        for ii in 0..2 {
            let face = removal.tan_face(ii).unwrap();
            let old = old.iter().find(|(f, _)| *f == face).unwrap().1;
            let eu = edge::edgeuse_of_face(&b, removal.sharp_edge().unwrap(), Some(face))
                .unwrap()
                .unwrap();
            let uv = eu1::uv_trim_curve(&b, eu).unwrap().0.unwrap();
            let trim = uv
                .certified_bounding_box(&k, &uv.natural_interval())
                .unwrap()
                .unwrap();
            let want = old.union(&Extent2d::from_extent3d(&trim));
            let got = crate::topology::face::p2::uv_domain(&b, face).unwrap();
            assert!(
                got.is_contained_by(&want, 1e-9) && want.is_contained_by(&got, 1e-9),
                "{ii}: {got:?} {want:?}"
            );
        }
        let [r, z] = removal.apex.unwrap();
        assert!((r - 6.0).abs() < 1e-9 && (z - 4.0).abs() < 1e-9, "{r} {z}");
        assert_eq!(b.face_list().len(), faces - 1);
        let sharp = edge::tolerance(&b, removal.sharp_edge().unwrap()).unwrap();
        assert!(sharp <= tol, "{sharp} {tol}");
        let after = widest_edge_tolerance(&b);
        assert!(after <= tol, "{after} {tol}");
    }

    fn widest_edge_tolerance(b: &Brep) -> f64 {
        b.edge_list()
            .iter()
            .map(|&e| edge::tolerance(b, e).unwrap())
            .fold(0.0, max2)
    }

    fn z_axis() -> Axis {
        Axis {
            origin: Point3::ZERO,
            dir: Vec3::new(0.0, 0.0, 1.0),
        }
    }

    #[test]
    fn profile_lines_of_the_coaxial_surfaces() {
        let k = Kernel::default();
        let axis = z_axis();
        let plane = Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 1.0),
        ));
        assert_eq!(
            profile_line(&plane, &axis, 1e-6),
            Some(([0.0, 2.0], [1.0, 0.0]))
        );
        let cylinder = Surface::from(
            Cone::new_cylinder_unbounded(&k, Point3::ZERO, Vec3::X, Vec3::Y, 5.0, false, true)
                .unwrap(),
        );
        assert_eq!(
            profile_line(&cylinder, &axis, 1e-6),
            Some(([5.0, 0.0], [0.0, 1.0]))
        );
        let cone = Surface::from(
            Cone::new_unbounded(&k, Point3::ZERO, Vec3::X, Vec3::Y, 5.0, 45.0, false, true)
                .unwrap(),
        );
        let (p, d) = profile_line(&cone, &axis, 1e-6).unwrap();
        assert_eq!(p, [5.0, 0.0]);
        let h = 0.5_f64.sqrt();
        assert!(
            (d[0] - h).abs() < 1e-12 && (d[1] - h).abs() < 1e-12,
            "{d:?}"
        );
        let tilted = Surface::from(Plane::from_normal(Point3::ZERO, Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(profile_line(&tilted, &axis, 1e-6), None);
        let offset = Surface::from(
            Cone::new_cylinder_unbounded(
                &k,
                Point3::new(3.0, 0.0, 0.0),
                Vec3::X,
                Vec3::Y,
                5.0,
                false,
                true,
            )
            .unwrap(),
        );
        assert_eq!(profile_line(&offset, &axis, 1e-6), None);
    }

    #[test]
    fn cylinder_section_bounds_enclose_the_height_of_a_tilted_plane() {
        const OFFSET: f64 = 1_099_511_627_776.0; // 2^40
        let k = Kernel::default();
        let origin = Point3::new(OFFSET, -OFFSET, OFFSET);
        let radius = 1e6;
        let cylinder =
            Cone::new_cylinder_unbounded(&k, origin, Vec3::X, Vec3::Y, radius, false, true)
                .unwrap();
        let slope = 1e-10;
        let plane = Plane::from_normal(origin + Vec3::Z * 4.0, Vec3::new(slope, 0.0, 1.0));
        let (height, _) = cylinder_section_bounds(&cylinder, &plane, 1e-7).unwrap();
        assert!(height.min() <= 4.0 - radius * slope);
        assert!(height.max() >= 4.0 + radius * slope);
    }

    /// A hole chamfer's plane `z = 0` and cylinder `r = 5` meet at `(5, 0)`.
    #[test]
    fn a_hole_chamfers_apex_is_closed_form() {
        let plane = ([0.0, 0.0], [1.0, 0.0]);
        let cylinder = ([5.0, 0.0], [0.0, 1.0]);
        assert_eq!(profile_apex(plane, cylinder), Some([5.0, 0.0]));
        assert_eq!(profile_apex(cylinder, plane), Some([5.0, 0.0]));
        assert_eq!(profile_apex(plane, ([0.0, 3.0], [1.0, 0.0])), None);
    }

    #[test]
    fn a_cone_against_the_axis_has_the_reversed_profile() {
        let k = Kernel::default();
        let down = Vec3::new(0.0, -1.0, 0.0);
        let cone = Surface::from(
            Cone::new_unbounded(&k, Point3::ZERO, Vec3::X, down, 5.0, 45.0, false, true).unwrap(),
        );
        let (p, d) = profile_line(&cone, &z_axis(), 1e-6).unwrap();
        let h = 0.5_f64.sqrt();
        assert_eq!(p, [5.0, 0.0]);
        assert!(
            (d[0] + h).abs() < 1e-12 && (d[1] - h).abs() < 1e-12,
            "{d:?}"
        );
    }

    /// A plane one degree off the axis is refused up front, not given an apex that drifts.
    #[test]
    fn a_plane_a_degree_off_the_axis_has_no_profile_line() {
        let a = 1.0_f64.to_radians();
        let tilted = Surface::from(Plane::from_normal(
            Point3::ZERO,
            Vec3::new(det::sin(a), 0.0, det::cos(a)),
        ));
        assert_eq!(profile_line(&tilted, &z_axis(), 1e-6), None);
    }

    /// A band's far edge lies on the apex circle only when its curve data proves it: an exact
    /// circle about the axis at the apex does; a spline through the apex circle at each of nine
    /// evenly spaced samples, dipping into the band between them, does not, and the band is left
    /// out; a ruling from the rail to the apex lies on the band, short of the apex.
    #[test]
    fn a_far_edge_on_the_apex_only_at_its_samples_leaves_the_band_out() {
        use crate::curve::ellipse::Ellipse;
        use crate::curve::line::Line;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_fit::p1::ParamMethod;

        let k = Kernel::default();
        let axis = z_axis();
        let (rail, apex, tol) = ([3.0, 9.0], [3.0, 10.0], 1e-6);
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let circle: Curve = Ellipse::create_canonical_circle(&k, &frame, 3.0, None, None)
            .unwrap()
            .into();
        let ivl = circle.natural_interval();
        assert_eq!(
            edge_toward_apex(&k, &circle, &ivl, rail, &axis, apex, tol).unwrap(),
            Some(true)
        );

        // Seventeen points at evenly spaced parameters round half the apex circle: the even ones
        // on it, the odd ones half-way down towards the rail.
        let points: Vec<Point3> = (0..=16)
            .map(|j| {
                let a = PI * f64::from(j) / 16.0;
                let z = if j % 2 == 0 { 10.0 } else { 9.5 };
                Point3::new(3.0 * det::cos(a), 3.0 * det::sin(a), z)
            })
            .collect();
        let spline = Curve::from(
            BSplineCurve::create_interpolating_curve(
                ParamMethod::Uniform,
                3,
                3,
                &points,
                &[],
                None,
                false,
            )
            .unwrap(),
        );
        let ivl = spline.natural_interval();
        let at = |f: f64| profile_point(&axis, spline.evaluate_point(&k, ivl.evaluate(f)).unwrap());
        for i in 0..=NUM_SAMPLES {
            let [r, z] = at(f64::from(i) / f64::from(NUM_SAMPLES));
            assert!(
                (r - 3.0).abs() < tol && (z - 10.0).abs() < tol,
                "sample {i}: {r}, {z}"
            );
        }
        let [_, z] = at(1.0 / 16.0);
        assert!((z - 9.5).abs() < tol, "{z}");
        assert_eq!(
            edge_toward_apex(&k, &spline, &ivl, rail, &axis, apex, tol).unwrap(),
            None
        );

        let ruling = Curve::from(Line::from_points(
            Point3::new(0.0, 3.0, 9.0),
            Point3::new(0.0, 3.0, 10.0),
            3,
        ));
        let ivl = ruling.natural_interval();
        assert_eq!(
            edge_toward_apex(&k, &ruling, &ivl, rail, &axis, apex, tol).unwrap(),
            Some(false)
        );
    }
}
