//! The end of an `NByOne` corner: the end rib and, at a mixed-convexity corner, the
//! surface extension and the cap topology around the original vertex.
//!
//! Upstream: `source/SMLib/src/SmFilletCorner.cpp` (606–667, 6177–6443).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`find_surface_extension_dist_at_corner`] | `sm_FindSurfaceExtensionDistAtCorner` |
//! | `finish_nx1_end` (crate) | tail of `SmFilletNx1Corner::MakeCornerTopology` |
//! | `ridge::ridge_end` (private) | none (solidcore-native, SolidCraft #15509: two end faces that meet on a ridge) |
//! | `rolled_rail_turns_back`, `rail_passes_side_edge_end` (crate) | none (solidcore-native) |
//!
//! Deviations: the solver is the caller's concrete solver object instead of a
//! `GetSolverType` cast. A failed variable-radius law evaluation is returned as its
//! error, where upstream's `SER` inside the `double` `SmVariableRadiusFS::GetFilletRadius`
//! yields its status code (1001, 1007) as the radius (#21908). The gap checks of a multi-neighbour end
//! face (vertex and side-edge geometry, extended-surface coincidence), the last statements of
//! `MakeCornerTopology`, are returned as an [`Nx1GapCheck`] for the caller, which
//! holds the corner table and solver store they need, to run before anything else; the
//! coincidence is tested only where a cap edge runs along the other side edge.
//! The end face at a tangent side is extended `CInfinity` and that side's cap edge is
//! `OnExtendEdge` (WR-600, the fork's tangency-labs/smlib@856b54e). At a multi-neighbour
//! end face whose side edges are both cliff edges, the end face is the side face whose
//! surface holds the other side edge or, where neither surface holds it and only one tangent
//! plane at the vertex holds the other side edge's direction there, that plane's face (WR-783);
//! otherwise, as upstream, the first side's, whatever its surface. There is no recursion.

mod chord_end;
mod foot;
pub(crate) mod reach;
mod ridge;
mod run_on;

use std::collections::BTreeMap;

use super::shape_not_built;
use crate::blend::blend_corner::rollover::SeamEnd;
use crate::blend::fillet_cliff_overflow::continued_surface;
use crate::blend::fillet_corner::p1::face_by_two_edgeuses;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::session::{FilletBody, FilletObject, SolverObject};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletGeomId, FilletVertex,
    FilletVertexType,
};
use crate::blend::fillet_solver::edge_section::edge_section;
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps};
use crate::blend::fillet_standard_solver::p1::VariableRadiusFs;
use crate::blend::fillet_tangent_rollover::{
    contact_beside_rolled_rail, planar_section, planar_section_of_stretch,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, CornerInput, CornerShape, CornerStep};
use crate::error::{EntityRef, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::intersect::point_class::PointClassType;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::primitive::api_curves::create_line_segment;
use crate::query::brep::{BrepFaceServices, FaceCaches};
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::procedural_blend::exact::revolved_circle_torus;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p7::LOOP_GAP_ZONES;
use crate::topology::brep::trim_extend::is_straight;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, Vertex, VertexId};

const OP: &str = "blend::fillet_corner::topology::make_nx1_corner_topology";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Where a chamfer that runs on into its end face cannot end there, at `step`
/// ([`BlendFailure::CornerUnbuildable`]).
#[track_caller]
fn run_into(step: CornerStep) -> SolidError {
    SolidError::blend(OP, BlendFailure::CornerUnbuildable(step))
}

/// The edge `edge` has no vertex at an end ([`CornerInput::EdgeWithoutVertex`]).
#[track_caller]
fn without_vertex(edge: EdgeId) -> SolidError {
    super::corner_input(
        OP,
        CornerInput::EdgeWithoutVertex,
        Some(EntityRef::Edge(edge)),
        SM_ERR_NULL_POINTER,
    )
}

/// The edge of the edge use `edgeuse` ([`BlendFailure::EdgeUseWithoutEdge`] where it has none).
fn edge_of(b: &Brep, edgeuse: EdgeuseId) -> Result<EdgeId> {
    eu1::edge(b, edgeuse)?.ok_or_else(|| {
        SolidError::blend_at(
            OP,
            BlendFailure::EdgeUseWithoutEdge,
            EntityRef::Edgeuse(edgeuse),
        )
    })
}

fn need<T>(value: Option<T>, reason: &'static str) -> Result<T> {
    value.ok_or_else(|| invalid(reason))
}

/// A cylindrical wall keeps its circular sections when an end cap extends it.
/// Recognise rational cylinders too, but certify the entire net before choosing
/// natural continuation. Keep the original parametrisation for the cap's trims.
fn cylindrical_end_wall(k: &Kernel, surface: &Surface) -> Result<bool> {
    optional_cylinder_proof(cylindrical_end_wall_proof(k, surface))
}

fn optional_cylinder_proof(proof: Result<bool>) -> Result<bool> {
    match proof {
        Err(error) if error.is_cancelled() => Err(error),
        // Recognition is optional evidence for Natural, not a new refusal.
        Err(_) => Ok(false),
        answer => answer,
    }
}

fn cylindrical_end_wall_proof(k: &Kernel, surface: &Surface) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Cone(cone) => Ok(cone.is_cylinder()),
        SurfaceKind::BSpline(net) => {
            let Some(analytic) = net.recognised_analytic(k)? else {
                return Ok(false);
            };
            let SurfaceKind::Cone(cone) = analytic.kind() else {
                return Ok(false);
            };
            if !cone.is_cylinder() {
                return Ok(false);
            }
            let frame = cone.rev().position();
            lies_on(
                net,
                &Implicit::Cone {
                    origin: frame.origin(),
                    axis: frame.z_axis(),
                    radius: cone.radius(0.0),
                    tan_angle: 0.0,
                },
            )
        }
        _ => Ok(false),
    }
}

/// A tangent end's rail can cross a natural boundary beyond the seam's trim.
/// Continue parallel to that boundary, on which the rib starts.
fn tangent_end_extension_sides(
    k: &Kernel,
    target: &Brep,
    surface: &Surface,
    face: FaceId,
    seam: EdgeId,
) -> Result<&'static [BoxSide]> {
    let Some(use_) = edge::edgeuse_of_face(target, seam, Some(face))? else {
        return Ok(&BoxSide::ALL);
    };
    let Some(trim) = eu1::uv_trim_curve_pointer(target, use_)? else {
        return Ok(&BoxSide::ALL);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let along: &[BoxSide] = match constant_trim_coordinates(trim)? {
        (None, Some(v)) if v == domain.min().y || v == domain.max().y => {
            &[BoxSide::UMin, BoxSide::UMax]
        }
        (Some(u), None) if u == domain.min().x || u == domain.max().x => {
            &[BoxSide::VMin, BoxSide::VMax]
        }
        _ => return Ok(&BoxSide::ALL),
    };
    let Some((centre, axis, major, minor)) = revolved_circle_torus(surface)? else {
        return Ok(&BoxSide::ALL);
    };
    let Some(net) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
        return Ok(&BoxSide::ALL);
    };
    if lies_on(
        &net,
        &Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        },
    )? {
        Ok(along)
    } else {
        Ok(&BoxSide::ALL)
    }
}

fn constant_trim_coordinates(trim: &Curve) -> Result<(Option<f64>, Option<f64>)> {
    // A coordinate is constant only when its affine coefficient vanishes or
    // both poles of a polynomial segment store that same coordinate.
    Ok(match trim.kind() {
        CurveKind::Line(line) => {
            let p = line.line_point();
            let d = line.line_vector();
            let scale = line.line_scale();
            if ![p.x, p.y, d.x, d.y, scale].into_iter().all(f64::is_finite) || scale == 0.0 {
                return Ok((None, None));
            }
            ((d.x == 0.0).then_some(p.x), (d.y == 0.0).then_some(p.y))
        }
        CurveKind::BSpline(curve) if curve.degree()? == 1 => {
            let [a, b] = curve.control_points()? else {
                return Ok((None, None));
            };
            if a.w != crate::nurbs::math::NOW
                || b.w != crate::nurbs::math::NOW
                || ![a.x, a.y, b.x, b.y].into_iter().all(f64::is_finite)
            {
                return Ok((None, None));
            }
            ((a.x == b.x).then_some(a.x), (a.y == b.y).then_some(a.y))
        }
        _ => (None, None),
    })
}

/// A sharp planar cap at the band's other end provides its own end surface.
/// Both side edges must lead directly to that plane at a three-face vertex.
fn opposite_end_has_own_plane(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeuseId,
    vertex: VertexId,
    angle: f64,
) -> Result<bool> {
    let Some(edge) = eu1::edge(target, filleted)? else {
        return Ok(false);
    };
    let far = match edge::start_end_vertices(target, edge)? {
        (Some(a), Some(b)) if a == vertex && b != vertex => b,
        (Some(a), Some(b)) if b == vertex && a != vertex => a,
        _ => return Ok(false),
    };
    let Some(across) = eu1::radial(target, filleted)? else {
        return Ok(false);
    };
    let (Some(a), Some(b)) = (
        eu1::corner_mate_edgeuse(target, filleted, Some(far))?,
        eu1::corner_mate_edgeuse(target, across, Some(far))?,
    ) else {
        return Ok(false);
    };
    let Some(cap) = face_by_two_edgeuses(target, Some(a), Some(b), None)? else {
        return Ok(false);
    };
    if eu1::face(target, filleted)? == Some(cap)
        || eu1::face(target, across)? == Some(cap)
        || !target
            .face(cap)?
            .surface
            .as_ref()
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
    {
        return Ok(false);
    }
    Ok(
        !super::check_tangential_edgeuse_at_vertex(k, target, a, far, angle)?
            && !super::check_tangential_edgeuse_at_vertex(k, target, b, far, angle)?,
    )
}

/// Whether the surface of `side`'s face holds the whole edge of `other` within `tol_3d`
/// (the surface's coincidence check, as the gap check runs it on the end face's extension).
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge use without face, surface, edge or curve; those
/// of the coincidence check.
fn face_holds_edge(
    k: &Kernel,
    target: &mut Brep,
    side: EdgeuseId,
    other: EdgeuseId,
    tol_3d: f64,
) -> Result<bool> {
    let face = need(eu1::face(target, side)?, "side edge use without face")?;
    let surface = need(
        crate::topology::face::p2::surface(target, face)?,
        "side face without surface",
    )?
    .clone_for_evaluation()?;
    let other_edge = need(eu1::edge(target, other)?, "side edge use without edge")?;
    let curve = need(edge::curve(target, other_edge)?, "side edge without curve")?
        .clone_for_evaluation()?;
    let interval = edge::interval(target, other_edge)?;
    // the face's own surface: its trimmed-surface services come from the B-rep
    let mut services = BrepFaceServices::with_caches(target, FaceCaches::new());
    Ok(surface
        .simple_coincidence_checker_with_context(
            k,
            &surface.natural_uv_domain_with_nurb(k)?,
            &curve,
            &interval,
            tol_3d,
            false,
            [
                Some(CacheObject::Curve(other_edge)),
                Some(CacheObject::Surface(face)),
            ],
            None,
            &mut services,
        )?
        .is_some())
}

/// Whether the surface of `side`'s face, continued as itself as far as the edge of `other`
/// reaches ([`continued_surface`]: over its own domain where that holds the edge, a cylinder,
/// cone, sphere or torus continued exactly), holds that whole edge within `tol_3d` (the
/// surface's coincidence check, as [`face_holds_edge`] runs it on the face's own domain). A
/// surface that does not continue exactly as far as the edge does not hold it.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge use without face, edge or curve; those of the
/// continuation and of the coincidence check.
pub(super) fn continued_face_holds_edge(
    k: &Kernel,
    target: &Brep,
    side: EdgeuseId,
    other: EdgeuseId,
    tol_3d: f64,
) -> Result<bool> {
    let face = need(eu1::face(target, side)?, "side edge use without face")?;
    let other_edge = need(eu1::edge(target, other)?, "side edge use without edge")?;
    let curve = need(edge::curve(target, other_edge)?, "side edge without curve")?
        .clone_for_evaluation()?;
    let interval = edge::interval(target, other_edge)?;
    // the continuation reaches the edge's ends and middle; the check below is over all of it
    let mut reach = Vec::new();
    for at in [0.0, 0.5, 1.0] {
        reach.push(curve.evaluate_point(k, interval.evaluate(at))?);
    }
    let continued = continued_surface(k, target, face, &reach, tol_3d)?;
    if !continued.exact || continued.gap > tol_3d {
        return Ok(false);
    }
    let surface = continued.surface;
    Ok(surface
        .simple_coincidence_checker::<crate::surface::surface::p4::NoObject>(
            k,
            &surface.natural_uv_domain_with_nurb(k)?,
            &curve,
            &interval,
            tol_3d,
            false,
            [None, None],
        )?
        .is_some())
}

/// Whether the edge of `other` leaves `vertex` in the tangent plane of `side`'s face there:
/// square to that face's normal at the vertex (read on `side` at its edge's end there) within
/// `ang_tol_deg`. The end cap's edge along `other` runs from the vertex to the rail's end on
/// it, so the cap can lie on that face's surface only if this holds. An edge that does not end
/// at the vertex, a zero tangent and a failed evaluation answer `false`; of a closed edge, the
/// tangent and the face's normal are read at its start. The normal is read without building a
/// UV trim curve (`use_3d_only`), so the test leaves `target` as it was.
///
/// # Errors
/// `Unported` and a cancellation; any other failure answers `false`.
fn edge_leaves_in_face(
    k: &Kernel,
    target: &mut Brep,
    side: EdgeuseId,
    other: EdgeuseId,
    vertex: VertexId,
    ang_tol_deg: f64,
) -> Result<bool> {
    super::or_false((|| {
        let side_edge = need(eu1::edge(target, side)?, "side edge use without edge")?;
        let other_edge = need(eu1::edge(target, other)?, "side edge use without edge")?;
        let Some(leaving) = tangent_leaving(k, target, other_edge, vertex)? else {
            return Ok(false);
        };
        let interval = edge::interval(target, side_edge)?;
        let t = if edge::start_vertex(target, side_edge)? == Some(vertex) {
            interval.min()
        } else if edge::end_vertex(target, side_edge)? == Some(vertex) {
            interval.max()
        } else {
            return Ok(false);
        };
        let options = eu3::BinormalOptions::default();
        let normal = eu3::evaluate_binormal(k, target, side, t, true, &options)?.face_normal;
        Ok(normal.is_perpendicular_to(leaving, ang_tol_deg))
    })())
}

/// `sm_FindSurfaceExtensionDistAtCorner`: an extension distance for the end surface of
/// an Nx1 or 3x2 mixed-convexity corner, `7.5` times the largest fillet radius of a
/// constant-radius solver, the distance of a constant-distance solver or the radius a
/// variable-radius solver has at the corner end of `fillet_edgeuse` (`0` for any other
/// solver, whose `SE(SM_ERR)` is only reported).
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge use without vertex use or edge (upstream
/// dereferences them); those of the variable-radius law evaluation
/// ([`variable_radius_at_vertex`]).
pub fn find_surface_extension_dist_at_corner(
    target: &Brep,
    fillet_edgeuse: EdgeuseId,
    solver: &mut SolverObject,
    corner_vertex: VertexId,
) -> Result<f64> {
    let mut ext_dist = 0.0;
    match solver {
        // return largest fillet radius
        SolverObject::ConstantRadius(cr) => {
            for i in 0..2 {
                let rad = cr.fillet_radius(i)?;
                if rad > ext_dist {
                    ext_dist = rad;
                }
            }
        }
        // return constant distance
        SolverObject::ConstantDistance(cd) => ext_dist = cd.distance(),
        // return radius at vertex
        SolverObject::VariableRadius(vr) => {
            ext_dist = variable_radius_at_vertex(target, fillet_edgeuse, vr, corner_vertex)?;
        }
        // SE(SM_ERR): reported only
        SolverObject::SurfaceSurface(_) => {}
    }

    // In prog_test, Fillet test my_test_suite_0 iter: 2 will create a surface
    // with a slight crease for extension values greater than about 7.5.
    let rad_factor = 7.5;
    Ok(rad_factor * ext_dist)
}

/// `SmVariableRadiusFS::GetFilletRadius` at the corner end of `fillet_edgeuse`: the law's
/// radius at the end of the filleted edge that lies on `corner_vertex`, by
/// [`FilletLaw::fillet_radius`](crate::blend::fillet_executive::p1::FilletLaw).
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge use without vertex use or edge (upstream
/// dereferences them); those of [`FilletLaw::fillet_radius`], among them the refusal of a
/// law continued past its curve to an unusable radius (the corner may have narrowed the
/// law to its setback, so the edge's end can be past the law's curve).
///
/// Not upstream: of a chamfer whose two offsets each follow their own law, the larger one there.
///
/// [`FilletLaw::fillet_radius`]: crate::blend::fillet_executive::p1::FilletLaw::fillet_radius
pub fn variable_radius_at_vertex(
    target: &Brep,
    fillet_edgeuse: EdgeuseId,
    vr: &VariableRadiusFs,
    corner_vertex: VertexId,
) -> Result<f64> {
    let e = need(eu1::edge(target, fillet_edgeuse)?, "edge use without edge")?;
    let ivl = edge::interval(target, e)?;
    let vu = need(
        eu1::vertexuse(target, fillet_edgeuse)?,
        "edge use without vertex use",
    )?;
    let vert = target.vertexuse(vu)?.vertex;
    let orient = eu1::orientation(target, fillet_edgeuse)?;
    let parameter = if (vert == Some(corner_vertex) && orient == OrientType::Opposite)
        || (vert != Some(corner_vertex) && orient == OrientType::Same)
    {
        ivl.max()
    } else {
        ivl.min()
    };
    // a copy: the evaluation may build the law's extension (`m_pExtendedLaw`), the solver's
    // own law keeps building it when it evaluates
    let radius = vr
        .law
        .clone()
        .fillet_radius(parameter, &vr.law_interval, vr.law_orientation)?;
    if vr.ratio.is_none() {
        return Ok(radius);
    }
    let ([w0, w1], _) = vr.clone().offset_weights(parameter)?;
    Ok(radius * w0.abs().max(w1.abs()))
}

/// Not upstream (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): where a rail
/// rolled over a smooth edge T of its face S onto the face X beyond ends, when the side edge E
/// at the corner's vertex (between S and the end face P) reaches T's vertex and the edge N there
/// between X and P turns back along E (a boss standing taller than the end face, whose foot runs
/// round the boss away from the rail). The end face's surface meets X along N's curve continued
/// back past that vertex, and the rail ends there, inside X: the cap's edge runs from the rail's
/// end along that continuation to the vertex, then along E.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnedBack {
    /// T's vertex at E's far end, where N starts.
    pub far: VertexId,
    /// N, the edge between X and the end face that turns back at `far`.
    pub edge: EdgeId,
    /// X, the face the rail rolled onto.
    pub face: FaceId,
}

/// A rail's end past its side edge's far end ([`rail_passes_side_edge_end`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PastEnd {
    /// The side edge E (as its own turned-back edge), its far vertex W and the rail's face S.
    pub turned: TurnedBack,
    /// How far past W along E the rail meets the end face's surface.
    pub past: f64,
    /// Where the end face stops at W and the round meets the face beyond S's next edge from
    /// there on ([`short_top_end`]): the point of the round's end nearest W, and the rail's end.
    /// `None` where the cap runs on to the rail's end along E's continuation.
    pub short: Option<[Point3; 2]>,
}

/// [`TurnedBack`] for the rail rolled onto `rolled` whose corner side edge use is `side` at the
/// corner's vertex `vertex`: `None` unless E's far vertex holds a smooth edge (within
/// `tangency_tol_rad`) between E's other face and `rolled`, and an edge between `rolled` and
/// the face of E it shares whose tangent leaving that vertex points back along E's arriving
/// tangent, nearer antiparallel to it than square (`turns_back`; at an exactly tangent T the
/// two are antiparallel, at one tangent only within the tolerance they are near it).
///
/// # Errors
/// Those of the topology walks, the evaluations and the tangency test.
pub(crate) fn rolled_rail_turns_back(
    k: &Kernel,
    target: &mut Brep,
    side: EdgeuseId,
    vertex: VertexId,
    rolled: FaceId,
    tangency_tol_rad: f64,
) -> Result<Option<TurnedBack>> {
    let Some(e) = eu1::edge(target, side)? else {
        return Ok(None);
    };
    if edge::is_closed(target, e)? {
        return Ok(None);
    }
    let (start, end) = (edge::start_vertex(target, e)?, edge::end_vertex(target, e)?);
    let (far, e_arrives_at_end) = if start == Some(vertex) {
        (end, true)
    } else if end == Some(vertex) {
        (start, false)
    } else {
        return Ok(None);
    };
    let Some(far) = far else {
        return Ok(None);
    };
    let e_faces = edge::faces(target, e, None)?;
    if e_faces.len() != 2 || e_faces.contains(&rolled) {
        return Ok(None);
    }
    let edges = crate::topology::vertex::edges(target, far, None)?;
    // T: between a face of E and `rolled`, smooth
    let mut rolled_off = None;
    for &t in &edges {
        if t == e {
            continue;
        }
        let t_faces = edge::faces(target, t, None)?;
        let Some(&s) = t_faces.iter().find(|f| e_faces.contains(f)) else {
            continue;
        };
        if !t_faces.contains(&rolled) {
            continue;
        }
        if crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
            k,
            target,
            t,
            tangency_tol_rad,
        )?
        .0
        {
            rolled_off = Some(s);
            break;
        }
    }
    let Some(s) = rolled_off else {
        return Ok(None);
    };
    let Some(&p) = e_faces.iter().find(|&&f| f != s) else {
        return Ok(None);
    };
    let tangent = |edge_id: EdgeId, at_end: bool| -> Result<Vec3> {
        crate::topology::vertex::edge_end_tangent(k, target, edge_id, !at_end)
    };
    // E's tangent arriving at `far`
    let te = if e_arrives_at_end {
        tangent(e, true)?
    } else {
        -tangent(e, false)?
    };
    for &n in &edges {
        if n == e || edge::is_closed(target, n)? {
            continue;
        }
        let n_faces = edge::faces(target, n, None)?;
        if !(n_faces.contains(&rolled) && n_faces.contains(&p)) {
            continue;
        }
        // N's tangent leaving `far`
        let Some(tn) = tangent_leaving(k, target, n, far)? else {
            continue;
        };
        if turns_back(te, tn) {
            return Ok(Some(TurnedBack {
                far,
                edge: n,
                face: rolled,
            }));
        }
    }
    Ok(None)
}

/// Not upstream (solidcore-native, [`TurnedBack`]): where a rail that did not roll ends past
/// its side edge's far end. The rail of solver `solver`'s rail `rail` lies on the face S of
/// the side edge E (`side`, at the corner's vertex `vertex`); E's other face is the end face
/// P. The rail ends where it crosses P's surface, on E's curve continued past E's far vertex
/// W, when all of these hold:
/// - the blend is a constant round or chamfer (`constant`, circular or linear section) between
///   two planes along a straight edge, and E is a line: the rail is then the line along the edge
///   through the section's contact on S, in closed form ([`planar_section`]), and it crosses E's
///   line at R. Where the other rail rolled onto the face beyond its own, a plane or a cylinder
///   along the edge, the contact is that of the ball on S and that face
///   ([`contact_beside_rolled_rail`]): the ball between the two planes is not the round's.
///   An edge that is a straight stretch of a longer curve ([`planar_section_of_stretch`]: the
///   foot of a bent wall) counts too, where W is farther from R than a loop's gap closes
///   ([`LOOP_GAP_ZONES`]): nearer, the corner's end at W is closed without the cap edge;
/// - R lies past W along E, by more than the body's tolerance;
/// - at W, an open edge N with a tangent there, between P and a face other than S, leaves W,
///   and every such N leaves it more than 45 degrees from running on along E's arriving
///   tangent (turned back, square to it or between, [`leaves_off_e`]): P's boundary stops at
///   W, so P does not reach R (a foot round's contact circle turning back on P, or a boss's
///   bottom edge square to E);
/// - R lies inside S, and no boundary edge of S crosses the open segment from W to R, the cap
///   edge's place on S's plane ([`edge_clear_of_segment`]). R is classified in S's interior,
///   or on the edge of S that runs on from W, where that edge only passes R within its
///   tolerance and is proved to run beyond the segment as the rail comes to it
///   ([`runs_beyond_segment`], #33644: a foot round's edge leaves W along E's line, so it
///   stays within its tolerance of R well past W). The second only for a round, whose end face
///   can stop at W instead ([`short_top_end`]): a chamfer's would keep an edge from W to R that
///   lies on that edge, and its corner at W builds. And only where W is farther from R
///   than a loop's gap closes ([`LOOP_GAP_ZONES`] of the body's tolerance, and the rounding of
///   the distance itself): nearer, the corner's end at W is closed and the blend builds without
///   the cap edge.
/// - P is a plane, or a cylinder that holds E's line from W to R (every point of the segment
///   within the body's tolerance of it, [`Cylinder::holds_segment`], so the segment is one of
///   its rulings to that tolerance), so R, on E's line, lies on P's surface: of the rail's
///   crossings with P's surface (two on a cylinder), the one on E's line.
///
/// The cap's edge then runs from the rail's end along E's continuation on S to W, then along
/// E: [`TurnedBack`] with E as its edge (whose continuation past W leaves W against E's own
/// tangent leaving W) and S as its face, together with how far past W along E the rail meets
/// P's surface (`past > tol`, so the end face can be extended to cover R). Where that cap edge
/// and the round's own end would lie on each other, the cap stops at W instead
/// ([`short_top_end`], `fit` the tolerance the round's end is made to). `None` otherwise (the
/// corner is as before).
///
/// # Errors
/// Those of the topology walks, the closed form's evaluations and drops, the curve's
/// recogniser and the classification.
// one decision, its conditions in order
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn rail_passes_side_edge_end(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    constant: bool,
    rail: usize,
    side: EdgeuseId,
    vertex: VertexId,
    fit: f64,
) -> Result<Option<PastEnd>> {
    use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
    let generator = solver.fsg.as_ref().map(
        crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type,
    );
    let round = matches!(generator, Some(FilletSurfaceGeneratorType::Circular));
    let constant_section = matches!(
        generator,
        Some(FilletSurfaceGeneratorType::Circular | FilletSurfaceGeneratorType::Linear)
    );
    if !constant || !constant_section || rail > 1 {
        return Ok(None);
    }
    let tol = target.tolerance();
    // the solver's edge, its faces and offsets
    let [Some(u0), Some(u1)] = solver.edgeuses else {
        return Ok(None);
    };
    let Some(filleted) = eu1::edge(target, u0)? else {
        return Ok(None);
    };
    let (Some(f0), Some(f1)) = (eu1::face(target, u0)?, eu1::face(target, u1)?) else {
        return Ok(None);
    };
    let faces = [f0, f1];
    let mut offsets = [0.0; 2];
    for (offset, i) in offsets.iter_mut().zip(0..2) {
        let Some(slot) = solver.surface(i)? else {
            return Ok(None);
        };
        *offset = slot.surface.offset_distance();
    }
    let (Some(&s_face), Some(&offset)) = (faces.get(rail), offsets.get(rail)) else {
        return Ok(None);
    };
    // E: from the corner's vertex to W, between S and P
    let Some(e) = eu1::edge(target, side)? else {
        return Ok(None);
    };
    if e == filleted || edge::is_closed(target, e)? {
        return Ok(None);
    }
    let (start, end) = (edge::start_vertex(target, e)?, edge::end_vertex(target, e)?);
    let far = if start == Some(vertex) {
        end
    } else if end == Some(vertex) {
        start
    } else {
        None
    };
    let Some(far) = far else {
        return Ok(None);
    };
    let e_faces = edge::faces(target, e, None)?;
    if e_faces.len() != 2 || !e_faces.contains(&s_face) {
        return Ok(None);
    }
    let Some(&p_face) = e_faces.iter().find(|&&f| f != s_face) else {
        return Ok(None);
    };
    // P a plane too, or a cylinder holding E's line (checked at R below): R, on E's line, is
    // then where the rail meets P's surface
    let p_cylinder = match target.face(p_face)?.surface.as_ref() {
        Some(surface) if surface.is_planar(k, tol)?.is_planar => None,
        Some(surface) => match cylinder_of(surface) {
            Some(cylinder) => Some(cylinder),
            None => return Ok(None),
        },
        None => return Ok(None),
    };
    // the rail in closed form, and E's line
    let whole = planar_section(k, target, filleted, faces, offsets)?;
    let of_stretch = whole.is_none();
    let section = match whole {
        Some(section) => section,
        None => match planar_section_of_stretch(k, target, filleted, faces, offsets)? {
            Some(section) => section,
            None => return Ok(None),
        },
    };
    let other = 1 - rail;
    let rolled_onto = match solver.rolled_edges.get(other) {
        // a rail on the sharp edge itself touches no face there
        Some(Some(_)) => None,
        _ => solver.rolled_faces.get(other).copied().flatten(),
    };
    let beside_rolled = match (rolled_onto, faces.get(other), offsets.get(other)) {
        (Some(onto), Some(&from), Some(&rolled_offset)) => contact_beside_rolled_rail(
            k,
            target,
            &section,
            (s_face, offset),
            ([from, onto], rolled_offset),
            solver.tangency_tolerance,
        )?,
        _ => None,
    };
    let Some(contact) = beside_rolled.or_else(|| section.contact(rail, offset)) else {
        return Ok(None);
    };
    let Some(e_curve) = edge::curve(target, e)?.cloned() else {
        return Ok(None);
    };
    if e_curve.is_line(k, 3, CURVE_TOL)?.is_none() {
        return Ok(None);
    }
    let origin = crate::topology::vertex::point(target, vertex)?;
    let w = crate::topology::vertex::point(target, far)?;
    let Ok(u) = (w - origin).unitize() else {
        return Ok(None);
    };
    // R: where the rail's line, contact + s d, crosses E's line, origin + l u (both on S's
    // plane); the two lines' nearest points, which must meet
    let d = section.d;
    let (a, b) = (d.dot(u), contact - origin);
    let det = 1.0 - a * a;
    if det.is_nan() || det <= DIR_TOL {
        return Ok(None);
    }
    let l = (b.dot(u) - a * b.dot(d)) / det;
    let s = (a * b.dot(u) - b.dot(d)) / det;
    let r = origin + u * l;
    let miss = (contact + d * s - r).length();
    if miss.is_nan() || miss > tol {
        return Ok(None);
    }
    let past = l - (w - origin).dot(u);
    if past.is_nan() || past <= tol {
        return Ok(None);
    }
    // the longest gap a loop closes, with the rounding of `past` (differences and products of
    // the points' coordinates): a rail that far past W to rounding takes the corner's end at W
    let size = [origin, w, r]
        .iter()
        .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
        .fold(0.0_f64, f64::max);
    let closes = LOOP_GAP_ZONES * tol + crate::nurbs::math::gamma(16) * size;
    if of_stretch && past <= closes {
        return Ok(None);
    }
    // a cylindrical P holds E's line from W to R: every point of the segment on it
    if let Some(cylinder) = &p_cylinder {
        if !cylinder.holds_segment(w, r, tol) {
            return Ok(None);
        }
    }
    // N at W: between P and a face other than S, one at least, none running on along E
    let mut stops = false;
    for n in crate::topology::vertex::edges(target, far, None)? {
        if n == e || edge::is_closed(target, n)? {
            continue;
        }
        let n_faces = edge::faces(target, n, None)?;
        if !n_faces.contains(&p_face) || n_faces.contains(&s_face) {
            continue;
        }
        let Some(tn) = tangent_leaving(k, target, n, far)? else {
            continue;
        };
        if !leaves_off_e(u, tn) {
            return Ok(None);
        }
        stops = true;
    }
    if !stops {
        return Ok(None);
    }
    // R on S
    let surface = need(
        target.face(s_face)?.surface.as_ref(),
        "side face without surface",
    )?
    .clone_for_evaluation()?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        r,
        &domain,
        &crate::surface::surface::p5::DropPointOptions::default(),
    )?;
    if !dropped.success {
        return Ok(None);
    }
    let mut class = crate::intersect::point_class::PointClassification::<EntityRef>::new(tol);
    crate::query::face::p2::point_classify(
        k,
        target,
        s_face,
        dropped.result_uv,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: tol,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    // the edge of S that R is on within its tolerance, if any: which side of it R is on is
    // decided below, not by the tolerance
    let passing = match (class.point_class(), class.object()) {
        (PointClassType::Face, _) => None,
        (PointClassType::Edge, Some(EntityRef::Edge(n))) if round && n != e && past > closes => {
            Some(n)
        }
        _ => return Ok(None),
    };
    // the cap edge from R to W on S: no boundary edge of S crosses it
    let normal = surface.evaluate_normal(
        k,
        dropped.result_uv,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?;
    let Ok(across) = normal.cross(u).unitize() else {
        return Ok(None);
    };
    let frame = SegmentFrame {
        w,
        along: u,
        across,
        length: (r - w).dot(u),
        tol,
    };
    for edge_id in crate::topology::face::p4::edges(target, s_face, None, false, None)? {
        if !edge_clear_of_segment(k, target, edge_id, far, &frame, round)? {
            return Ok(None);
        }
    }
    if let Some(n) = passing {
        if !runs_beyond_segment(target, n, far, &frame, contact)? {
            return Ok(None);
        }
    }
    // the round's own end from R back to W, where P is a plane square to the blend
    let other = offsets
        .get(1 - rail)
        .and_then(|&across| section.contact(1 - rail, across));
    let short = match other {
        Some(other) if round && p_cylinder.is_none() && past > closes => {
            let centre = section.m + section.x * section.centre.0 + section.y * section.centre.1;
            let arc = EndArc {
                centre: centre + d * s,
                axis: d,
                from: r,
                to: other + d * s,
            };
            // (a failure in this decision leaves the cap as it was)
            crate::error::ignored(short_top_end(
                k,
                target,
                [s_face, p_face],
                e,
                far,
                &frame,
                contact,
                &arc,
                fit,
            ))?
            .flatten()
            .map(|at| [at, r])
        }
        _ => None,
    };
    Ok(Some(PastEnd {
        turned: TurnedBack {
            far,
            edge: e,
            face: s_face,
        },
        past,
        short,
    }))
}

/// The round's end on a plane square to its edge: the arc about `centre`, square to `axis`,
/// from the rail's end `from` to the other rail's end `to`.
struct EndArc {
    centre: Point3,
    axis: Vec3,
    from: Point3,
    to: Point3,
}

/// Not upstream (#33644): where the end face P has to stop at W instead of running on beside S
/// to the rail's end R: the point W' of the round's end `arc` nearest W, or `None` where P runs
/// on to R.
///
/// The arc leaves R along S, so along E's line, and passes W at only about `d² / 2r` (d from W
/// to R, r the round's radius). The cap's edge from R to W along E's line and the arc then bound
/// a spike of P between them. Where the edge N of S that runs on from W passes R within the
/// tolerances of the two (`fit` for the edges the blend makes), the cap's edge is joined to N
/// and takes the tolerance that covers N at R, twice their distance. Where the whole spike is
/// within that tolerance, the arc from W' to R lies on the cap's edge: P has two edges on each
/// other there, which no valid face has. P then ends at W, where the arc passes it at W', and
/// from there to R the round meets the face across N directly: the arc from R to W' and N from W
/// to R are one edge of the result, used once by each of the two faces.
///
/// N is the only other edge of S at W, and proved to run beyond the segment from W to R
/// ([`runs_beyond_segment`]). The arc is in P's plane, so the blend's edge has to be square to
/// it: `axis` within the body's tolerance of P's normal over the radius. The arc's distance from
/// N is taken at its quarters; a wrong answer there cannot make a wrong body, as the stitch
/// measures the two edges before it joins them.
///
/// # Errors
/// Those of the topology walks, the drop, and the closest points.
#[allow(clippy::too_many_arguments)] // the end, as `rail_passes_side_edge_end` finds it
fn short_top_end(
    k: &Kernel,
    target: &Brep,
    [s_face, p_face]: [FaceId; 2],
    e: EdgeId,
    far: VertexId,
    frame: &SegmentFrame,
    contact: Point3,
    arc: &EndArc,
    fit: f64,
) -> Result<Option<Point3>> {
    // N: the one other edge of S at W
    let mut next = None;
    for n in crate::topology::vertex::edges(target, far, None)? {
        if n == e || !edge::faces(target, n, None)?.contains(&s_face) {
            continue;
        }
        if next.is_some() {
            return Ok(None);
        }
        next = Some(n);
    }
    let Some(n) = next else {
        return Ok(None);
    };
    if !runs_beyond_segment(target, n, far, frame, contact)? {
        return Ok(None);
    }
    if !arc_in_plane(k, target, p_face, frame, arc)? {
        return Ok(None);
    }
    let radius = arc.from.distance(arc.centre);
    let on_arc = |towards: Vec3| -> Option<Point3> {
        towards.unitize().ok().map(|t| arc.centre + t * radius)
    };
    // W', on the arc before its other end
    let Some(at) = on_arc(frame.w - arc.centre) else {
        return Ok(None);
    };
    let (back, whole) = (arc.from.distance(at), arc.from.distance(arc.to));
    if back.is_nan() || whole.is_nan() || back >= whole {
        return Ok(None);
    }
    // the cap's edge is joined to N, and covers N at R
    let distance = |p: Point3| -> Result<f64> {
        Ok(
            crate::query::api_queries::edge_closest_point(k, target, n, p)?
                .closest
                .distance,
        )
    };
    let own = edge::tolerance(target, n)?;
    let near = distance(arc.from)?;
    if near.is_nan() || near > fit + own {
        return Ok(None);
    }
    let covers = (2.0 * near).max(fit).max(own);
    let gap = at.distance(frame.w);
    if gap.is_nan() || gap > covers {
        return Ok(None);
    }
    let (first, last) = (arc.from - arc.centre, at - arc.centre);
    for part in [0.25, 0.5, 0.75] {
        let Some(p) = on_arc(first + (last - first) * part) else {
            return Ok(None);
        };
        let gap = distance(p)?;
        if gap.is_nan() || gap > covers {
            return Ok(None);
        }
    }
    Ok(Some(at))
}

/// Whether the plane P (`p_face`, through `frame`'s W) holds `arc`: the arc's axis is within the
/// body's tolerance of P's normal over the arc's radius. NaN is not: the comparison fails.
///
/// # Errors
/// Those of the drop and the evaluation; a face without surface.
fn arc_in_plane(
    k: &Kernel,
    target: &Brep,
    p_face: FaceId,
    frame: &SegmentFrame,
    arc: &EndArc,
) -> Result<bool> {
    let surface = need(
        target.face(p_face)?.surface.as_ref(),
        "end face without surface",
    )?
    .clone_for_evaluation()?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        frame.w,
        &domain,
        &crate::surface::surface::p5::DropPointOptions::default(),
    )?;
    if !dropped.success {
        return Ok(false);
    }
    let normal = surface.evaluate_normal(
        k,
        dropped.result_uv,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?;
    let Ok(normal) = normal.unitize() else {
        return Ok(false);
    };
    Ok(normal.cross(arc.axis).length() * arc.from.distance(arc.centre) <= frame.tol)
}

/// The open segment from W to R on S's plane, in its own frame: `along` from W towards R,
/// `across` square to it in the plane, `length` its length, `tol` the body's tolerance.
struct SegmentFrame {
    w: Point3,
    along: Vec3,
    across: Vec3,
    length: f64,
    tol: f64,
}

impl SegmentFrame {
    /// `p` in the frame: along and across the segment from W.
    fn coords(&self, p: Point3) -> (f64, f64) {
        let v = p - self.w;
        (v.dot(self.along), v.dot(self.across))
    }
}

/// Whether the boundary edge `n` of S leaves W (the vertex `far`) on the other side of
/// `frame`'s segment from the rail, whose point `contact` lies on S before the segment. For an
/// edge proved to keep to one closed side of the segment's line ([`edge_clear_of_segment`]),
/// its other end tells which side that is. S lies along the rail, and `n` bounds it there only
/// beyond the segment, so the segment and its end R are in S, however near `n` passes them.
/// `false` where `n` does not leave W, or where its other end or `contact` is not off the
/// segment's line by more than the tolerance. NaN is not: the comparisons fail.
///
/// # Errors
/// Those of the topology queries.
fn runs_beyond_segment(
    target: &Brep,
    n: EdgeId,
    far: VertexId,
    frame: &SegmentFrame,
    contact: Point3,
) -> Result<bool> {
    let other = match (edge::start_vertex(target, n)?, edge::end_vertex(target, n)?) {
        (Some(start), Some(end)) if start == far && end != far => end,
        (Some(start), Some(end)) if end == far && start != far => start,
        _ => return Ok(false),
    };
    let (_, edge_side) = frame.coords(crate::topology::vertex::point(target, other)?);
    let (_, rail_side) = frame.coords(contact);
    Ok((edge_side > frame.tol && rail_side < -frame.tol)
        || (edge_side < -frame.tol && rail_side > frame.tol))
}

/// Points whose hull holds a piece of a curve ([`hull_over`]).
struct Hull {
    points: Vec<Point3>,
    /// The error of the piece's extraction on its homogeneous coefficients.
    extract_err: f64,
    /// Its smallest weight.
    w_min: f64,
}

impl Hull {
    /// The rounding of the points' coordinates in `frame`, as [`edge_clear_of_segment`] counts
    /// it: the extraction's error carried through the quotient by a weight (as
    /// `RailPiece::ball` widens it), then the frame's own. `None` where it is not finite.
    fn rounding(&self, frame: &SegmentFrame) -> Option<f64> {
        let size = self
            .points
            .iter()
            .chain(std::iter::once(&frame.w))
            .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
            .fold(frame.length.abs(), f64::max);
        let carried = if self.extract_err > 0.0 {
            self.extract_err * (1.0 + size) / (self.w_min - self.extract_err)
        } else {
            0.0
        };
        let err = crate::nurbs::math::gamma(16) * size + carried;
        (size.is_finite() && err.is_finite()).then_some(err)
    }
}

/// The Euclidean control points of `nurb` over `[lo, hi]`, a part of its knot range, which hold
/// its curve there in their hull; `None` for a 2D or non-finite net, or a weight not proved
/// positive.
///
/// # Errors
/// Those of the extraction.
fn hull_over(nurb: &NurbCurve, lo: f64, hi: f64) -> Result<Option<Hull>> {
    use crate::nurbs::math::{gamma, NOW, NOZ};
    let (Some(&first), Some(&last)) = (nurb.knots().first(), nurb.knots().last()) else {
        return Ok(None);
    };
    let mut extract_err = 0.0_f64;
    let segment = if first < lo || hi < last {
        let largest = nurb
            .cpts()
            .iter()
            .flat_map(|c| {
                let wt = if c.w == NOW { 1.0 } else { c.w };
                [c.x.abs(), c.y.abs(), c.z.abs(), wt.abs()]
            })
            .fold(0.0_f64, f64::max);
        extract_err = gamma(16 * (nurb.degree() + 1)) * largest;
        nurb.extract_seg(lo, hi)?
    } else {
        nurb.clone()
    };
    let mut w_min = f64::INFINITY;
    let mut points = Vec::new();
    for c in segment.cpts() {
        if c.z == NOZ {
            return Ok(None);
        }
        let wt = if c.w == NOW { 1.0 } else { c.w };
        // weights proved positive keep the curve in the hull
        let finite = c.x.is_finite() && c.y.is_finite() && c.z.is_finite();
        if !(finite && crate::geom::certified::above(wt - extract_err, 0.0)) {
            return Ok(None);
        }
        w_min = w_min.min(wt);
        points.push(Point3::new(c.x / wt, c.y / wt, c.z / wt));
    }
    Ok(Some(Hull {
        points,
        extract_err,
        w_min,
    }))
}

/// How often [`keeps_to_side`] halves a piece. The control points of a piece lie off its curve by
/// a share that falls with the square of its length, so ten halvings take the worst net to about
/// a millionth of what it was.
const SIDE_HALVINGS: u32 = 10;

/// Whether `nurb` over `[lo, hi]` is proved to pass the line of `frame`'s segment nowhere by more
/// than the tolerance, seen from the side `side` (1 for `h >= 0`, -1 for `h <= 0`): the control
/// points of each piece are on that side within the tolerance less their rounding, and a piece
/// whose are not is halved.
///
/// # Errors
/// Those of the extraction.
fn keeps_to_side(
    nurb: &NurbCurve,
    lo: f64,
    hi: f64,
    frame: &SegmentFrame,
    side: f64,
) -> Result<bool> {
    let mut pieces = vec![(lo, hi, 0)];
    while let Some((lo, hi, halvings)) = pieces.pop() {
        let Some(hull) = hull_over(nurb, lo, hi)? else {
            return Ok(false);
        };
        let Some(err) = hull.rounding(frame) else {
            return Ok(false);
        };
        let least = err - frame.tol;
        if hull
            .points
            .iter()
            .all(|&p| side * frame.coords(p).1 >= least)
        {
            continue;
        }
        let middle = lo + 0.5 * (hi - lo);
        if halvings == SIDE_HALVINGS || !(lo < middle && middle < hi) {
            return Ok(false);
        }
        pieces.push((middle, hi, halvings + 1));
        pieces.push((lo, middle, halvings + 1));
    }
    Ok(true)
}

/// Whether the boundary edge `edge_id` of S is proved not to cross the open segment of
/// `frame` (from W, the vertex `far`, to R), with the points in `frame`'s coordinates (a
/// along, h across) and `err` the rounding of each coordinate: `gamma(16)` of the largest
/// coordinate involved (the subtraction, the three-term dot product, and the quotient by a
/// weight), plus, for a B-spline whose edge is a part of its NURB, the extraction's: its knot
/// insertions leave each homogeneous coefficient within `gamma(16 (p + 1))` of the NURB's
/// largest (as [`crate::query::distance_bound`] counts them), carried through the quotient by
/// the smallest weight less that error.
/// - An edge with no end at W must keep clear by more than the tolerance plus `err`: its
///   points (a line's ends, a B-spline's Euclidean control points, which hold its curve in
///   their hull where the weights are positive) all lie before W, all past R, or all on one
///   side of the segment's line, each by more than that.
/// - An edge with an end at W must lie in one closed half-plane of the segment's line,
///   within `err` (every point's `h >= -err`, or every point's `h <= err`): it then never
///   reaches the other side by more than `err`, so it does not cross the segment. It may
///   touch the line h = 0 (within `err`) anywhere along the segment, not only at W; touching
///   is not crossing, and that is all this proves. A fitted B-spline tangent to the line at W
///   can pass it there by a part of its fit: it is held to the side within the tolerance instead,
///   piece by piece ([`keeps_to_side`]), where it does not keep to both, and for a `round` only: a
///   chamfer ended past W there can leave a later face move no way to close. A line from W running along the segment's
///   line toward R (its far end within the tolerance of the line, ahead of W) lies on the
///   segment and is not clear.
///
/// A circle or another conic is checked on its exact spline form, over the same parameters. A
/// curve of another kind, a 2D or non-finite net, or a weight not proved positive is not
/// proved.
///
/// # Errors
/// Those of the topology queries, the recogniser, the extraction and the evaluations.
fn edge_clear_of_segment(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    far: VertexId,
    frame: &SegmentFrame,
    round: bool,
) -> Result<bool> {
    let Some(curve) = edge::curve(target, edge_id)?.cloned() else {
        return Ok(false);
    };
    let ivl = edge::interval(target, edge_id)?;
    let at_w = edge::start_vertex(target, edge_id)? == Some(far)
        || edge::end_vertex(target, edge_id)? == Some(far);
    let mut spline = None;
    let hull = if curve.is_line(k, 3, CURVE_TOL)?.is_some() {
        Hull {
            points: vec![
                curve.evaluate_point(k, ivl.min())?,
                curve.evaluate_point(k, ivl.max())?,
            ],
            extract_err: 0.0,
            w_min: 1.0,
        }
    } else {
        // a circle or another conic is checked on its exact spline form, over the same parameters
        let Some(nurb) = curve.b_spline_base().and_then(|base| base.nurb.as_ref()) else {
            return Ok(false);
        };
        let (Some(&first), Some(&last)) = (nurb.knots().first(), nurb.knots().last()) else {
            return Ok(false);
        };
        let (lo, hi) = (ivl.min(), ivl.max());
        if !(first <= lo && lo < hi && hi <= last) {
            return Ok(false);
        }
        let Some(hull) = hull_over(nurb, lo, hi)? else {
            return Ok(false);
        };
        spline = Some((nurb, lo, hi));
        hull
    };
    let Some(err) = hull.rounding(frame) else {
        return Ok(false);
    };
    let points = hull.points;
    let Some(&last_point) = points.last() else {
        return Ok(false);
    };
    let coords: Vec<(f64, f64)> = points.iter().map(|&p| frame.coords(p)).collect();
    let clear = frame.tol + err;
    if at_w {
        if curve.is_line(k, 3, CURVE_TOL)?.is_some() {
            // the line's end away from W
            let first_point = points.first().copied().unwrap_or(last_point);
            let away = if first_point.distance(frame.w) > last_point.distance(frame.w) {
                first_point
            } else {
                last_point
            };
            let (a, h) = frame.coords(away);
            if !(a.is_finite() && h.is_finite()) {
                return Ok(false);
            }
            // along the segment's line, ahead of W: on the segment
            if h.abs() <= clear && a > 0.0 {
                return Ok(false);
            }
            return Ok(true);
        }
        let above = coords.iter().all(|&(_, h)| h >= -err);
        let below = coords.iter().all(|&(_, h)| h <= err);
        if above || below {
            return Ok(true);
        }
        // a chamfer keeps its end at W there
        if !round {
            return Ok(false);
        }
        // N tangent to E at W, its curve fitted: the control points beside W can lie past the
        // line by more than the curve does
        let Some((nurb, lo, hi)) = spline else {
            return Ok(false);
        };
        // (on both sides within the tolerance, it runs along the line: not proved)
        let (up, down) = (
            keeps_to_side(nurb, lo, hi, frame, 1.0)?,
            keeps_to_side(nurb, lo, hi, frame, -1.0)?,
        );
        return Ok(up != down);
    }
    let all = |f: &dyn Fn(f64, f64) -> bool| coords.iter().all(|&(a, h)| f(a, h));
    Ok(all(&|a, _| a < -clear)
        || all(&|a, _| a > frame.length + clear)
        || all(&|_, h| h > clear)
        || all(&|_, h| h < -clear))
}

/// The tolerance [`rail_passes_side_edge_end`] recognises a side edge's curve as a line
/// within, as [`crate::blend::fillet_tangent_rollover`] recognises the filleted edge's.
const CURVE_TOL: f64 = 1.0e-8;

/// The sine squared below which [`rail_passes_side_edge_end`] takes the rail and the side edge
/// as parallel (no crossing).
const DIR_TOL: f64 = 1.0e-9;

/// Not upstream (solidcore-native, [`TurnedBack`]): whether N's tangent `tn` leaving T's vertex
/// points back along E's tangent `te` arriving there: within 45 degrees of antiparallel
/// ([`TURNED_BACK_COS`]), `te·tn <= -cos(45°) |te| |tn|`, and at a negative dot product. A
/// tangent only past square to E is not turned back. A zero vector, and NaN, do not turn back:
/// every comparison with NaN fails.
///
/// Why 45 degrees, and not the tangency tolerance: E and N lie on P∩S and P∩X, so they run
/// along `nP × nS` and `nP × nX` (n the surfaces' normals at the vertex). T is smooth when nX
/// lies within δ (the tangency tolerance) of nS, and the angle β between the two lines in P is
/// then the angle between the projections of nS and nX onto P. With φ the angle between nP
/// and nS, the worst direction of the offset (part square to the nP, nS plane, part tilted
/// towards nP, which also shrinks the projection) gives
/// `tan β = sin δ / sqrt(sin²φ cos²δ - cos²φ sin²δ)`, so β can exceed δ many times over where
/// P meets S at a shallow angle (δ 0.02, φ 20°: β 0.0585). A turned-back N lies at β from
/// antiparallel and a continuing one at β from parallel, so the classes divide at square;
/// 45 degrees is the line midway between antiparallel and square, which every
/// tolerance-tangent input with `sin φ >= tan δ sqrt(1 + cos²φ)` (about `√2 tan δ`: φ above
/// 2.43° at δ 0.03) meets (`β <= 45°`), with the edge curves' own fitting error taken out of
/// the remaining margin. Below that, a T counted smooth may be classed not turned back: the
/// vertex then takes the type it had before the turned-back case was recognised. Rounding of
/// the dot product and the lengths (a few ulps relative) moves the decision only within
/// ~1e-15 rad of 45 degrees.
fn turns_back(te: Vec3, tn: Vec3) -> bool {
    let d = te.dot(tn);
    d < 0.0 && d <= -(TURNED_BACK_COS * te.length() * tn.length())
}

/// The cosine of the largest angle from antiparallel, 45 degrees (midway between antiparallel
/// and square), at which N's tangent counts as turned back along E's ([`turns_back`]).
const TURNED_BACK_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Not upstream (solidcore-native, [`rail_passes_side_edge_end`]): whether N's tangent `tn`
/// leaving W does not run on along E's tangent `te` arriving there: more than 45 degrees from
/// parallel ([`TURNED_BACK_COS`]), `te·tn < cos(45°) |te| |tn|`, so turned back, square to E
/// or between. The counterpart of [`turns_back`], divided at the same 45 degrees: here only a
/// margin between an N that runs on along E (P continuing past W) and one that does not; a
/// boss's bottom edge square to E lies 45 degrees from either side of it. A zero vector, and
/// NaN, do not leave off E: the comparison fails.
fn leaves_off_e(te: Vec3, tn: Vec3) -> bool {
    te.dot(tn) < TURNED_BACK_COS * te.length() * tn.length()
}

/// A cylinder's axis, through `origin` along the unit `axis`, and its `radius`
/// ([`cylinder_of`]).
struct Cylinder {
    origin: Point3,
    axis: Vec3,
    radius: f64,
}

impl Cylinder {
    /// Whether every point of the segment from `a` to `b` lies on the cylinder within `tol`,
    /// in closed form: with `p` and `q` the parts of `a - origin` and `b - a` square to the
    /// axis, a point's distance from the axis is `|p + t q|` for `t` in [0, 1], convex in `t`,
    /// so it is largest at an end and smallest at the segment's nearest point to the axis
    /// (`t = -p·q / q·q`, clamped; `a` where `q` is zero, a ruling). Those three distances
    /// must lie within `tol` of the radius, less the rounding of the projections taken in the
    /// cylinder's frame (`gamma`). NaN does not: the comparisons fail.
    fn holds_segment(&self, a: Point3, b: Point3, tol: f64) -> bool {
        use crate::nurbs::math::gamma;
        let square = |v: Vec3| v - self.axis * v.dot(self.axis);
        let (p, q) = (square(a - self.origin), square(b - a));
        let qq = q.dot(q);
        let t = if qq > 0.0 {
            (-p.dot(q) / qq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let size = (a - self.origin).length() + (b - a).length() + self.radius;
        let slack = tol - gamma(16) * size;
        p.length() - self.radius <= slack
            && (p + q).length() - self.radius <= slack
            && self.radius - (p + q * t).length() <= slack
    }
}

/// The cylinder `surface` is (a cone of no semi-angle, `Cone::is_cylinder`), unbounded along
/// its axis; `None` for any other surface, or an axis or radius that is not a finite, nonzero
/// one.
fn cylinder_of(surface: &Surface) -> Option<Cylinder> {
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return None;
    };
    if !cone.is_cylinder() {
        return None;
    }
    let place = cone.rev().position();
    let axis = place.z_axis().unitize().ok()?;
    let radius = cone.radius(0.0);
    (radius.is_finite() && radius > 0.0).then(|| Cylinder {
        origin: place.origin(),
        axis,
        radius,
    })
}

/// Not upstream (solidcore-native, [`TurnedBack`]): the tangent of the edge `edge` leaving its
/// end `vertex`, along its curve away from it (the curve's tangent at its start, reversed at
/// its end); `None` where `vertex` is neither end. For an open edge: a closed one leaves its
/// vertex both ways.
///
/// # Errors
/// Those of the topology walks and the evaluation.
pub(crate) fn tangent_leaving(
    k: &Kernel,
    target: &Brep,
    edge: EdgeId,
    vertex: VertexId,
) -> Result<Option<Vec3>> {
    if edge::start_vertex(target, edge)? == Some(vertex) {
        Ok(Some(crate::topology::vertex::edge_end_tangent(
            k, target, edge, true,
        )?))
    } else if edge::end_vertex(target, edge)? == Some(vertex) {
        Ok(Some(-crate::topology::vertex::edge_end_tangent(
            k, target, edge, false,
        )?))
    } else {
        Ok(None)
    }
}

/// A fillet vertex on the original vertex `tb.far` (`SM_FV_ON_VERTEX`), for a [`TurnedBack`]
/// cap edge.
fn turned_back_vertex(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    tb: TurnedBack,
) -> Result<VertexId> {
    let fv = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
        point: Point3::ZERO,
        tolerance: 0.0,
        ..Vertex::default()
    })?;
    pseudo.insert_fillet_vertex(fv, FilletVertex::new(k, Some(corner)));
    let record = pseudo.fillet_vertex_mut(fv)?;
    record.set_point_class(PointClassType::Vertex, Some(EntityRef::Vertex(tb.far)));
    record.set_fillet_vertex_type(FilletVertexType::OnVertex);
    Ok(fv)
}

/// A fillet vertex at the known point `at` (`SM_FV_PRECOMPUTED`, processed), whose class the
/// caller sets.
fn precomputed_vertex(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    at: Point3,
) -> Result<VertexId> {
    let fv = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
        point: at,
        tolerance: 0.0,
        ..Vertex::default()
    })?;
    pseudo.insert_fillet_vertex(fv, FilletVertex::new(k, Some(corner)));
    let record = pseudo.fillet_vertex_mut(fv)?;
    record.set_fillet_vertex_type(FilletVertexType::Precomputed);
    record.set_status(FilStatus::Processed);
    Ok(fv)
}

/// A rolled cap crosses the common seam of its old and new supports. For a planar
/// end and a straight seam the crossing is a line/plane event, including a crossing
/// in the interior of the seam (there need not be a target vertex there). Any other seam
/// (#17221: the circle where a round post runs into the round of its top edge) crosses the
/// end's plane where the exact curve does.
fn rolled_cap_split(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    solver: &FilletSolver,
    rail_vertex: VertexId,
    end_face: FaceId,
    vertex: VertexId,
) -> Result<Option<(Point3, FaceId, FaceId)>> {
    let Some(EntityRef::Edgeuse(side)) = pseudo.fillet_vertex(rail_vertex)?.point_class_object()
    else {
        return Ok(None);
    };
    let rail = solver.find_index_of_rail_x_side_edgeuse(target, side)?;
    let Some(rolled) = solver.rolled_faces.get(rail).copied().flatten() else {
        return Ok(None);
    };
    if solver.rolled_edges.get(rail).is_some_and(Option::is_some) {
        return Ok(None);
    }
    let Some(old) = eu1::face(target, side)? else {
        return Ok(None);
    };
    let surface = need(
        target.face(end_face)?.surface.as_ref(),
        "cap end has no surface",
    )?
    .clone_for_evaluation()?;
    let tol = target.tolerance();
    if !surface.is_planar(k, tol)?.is_planar {
        return Ok(None);
    }
    let uv = surface.natural_uv_domain_with_nurb(k)?.mid();
    let p = surface.evaluate_point(k, uv)?;
    let n = surface.evaluate_normal(
        k,
        uv,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?;
    let at = target.vertex(vertex)?.point;
    let mut nearest: Option<(Point3, f64)> = None;
    // The nearest crossing of a bent seam: a circle crosses the plane again on its far side. It
    // runs across the cap, not along it, so the cap is split there whichever surfaces it parts,
    // two bands of one cylinder too.
    let mut bent: Option<(Point3, f64)> = None;
    for seam in crate::topology::face::p4::edges(target, old, None, false, None)? {
        if !edge::faces(target, seam, None)?.contains(&rolled) {
            continue;
        }
        if !crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
            k,
            target,
            seam,
            solver.tangency_tolerance,
        )?
        .0
        {
            continue;
        }
        let Some(curve) = edge::curve(target, seam)? else {
            continue;
        };
        let Some((origin, direction)) = curve.is_line(k, 3, tol)? else {
            let run = edge::interval(target, seam)?;
            for t in
                crate::intersect::api_intersectors::curve_plane_parameters(k, curve, &run, p, n)?
            {
                let point = curve.evaluate_point(k, t)?;
                let distance = point.distance(at);
                if distance > tol && bent.is_none_or(|(_, d)| distance < d) {
                    bent = Some((point, distance));
                }
            }
            continue;
        };
        let denominator = n.dot(direction);
        if !denominator.is_finite() || denominator.abs() <= EFF_ZERO {
            continue;
        }
        let point = origin + direction * (n.dot(p - origin) / denominator);
        let interval = edge::interval(target, seam)?;
        let a = curve.evaluate_point(k, interval.min())?;
        let b = curve.evaluate_point(k, interval.max())?;
        if (point - a).dot(point - b) > tol * tol {
            continue;
        }
        // Split only if the old cap vertex is genuinely off the new support.
        // In particular, two patches of the same cylinder need no split, even
        // when the vertex is outside the new patch's angular trim interval.
        if crate::blend::fillet_tangent_rollover::support_contains_point(
            k, target, rolled, point, direction, at,
        )? != Some(false)
        {
            continue;
        }
        // A real boundary vertex here already connects the old side edge to
        // the rolled face's edge on the end face. Its native cap chain needs no
        // synthetic split vertex (for example, a boss's existing foot rim).
        if cap_boundary_vertex_exists(target, rolled, end_face, point, tol)? {
            continue;
        }
        let distance = point.distance(at);
        if distance > tol && nearest.is_none_or(|(_, d)| distance < d) {
            nearest = Some((point, distance));
        }
    }
    if let Some((point, distance)) = bent {
        if nearest.is_none_or(|(_, d)| distance < d)
            && !cap_boundary_vertex_exists(target, rolled, end_face, point, tol)?
        {
            nearest = bent;
        }
    }
    Ok(nearest.map(|(point, _)| (point, old, rolled)))
}

/// Whether the native cap boundary already connects the two supports at the event.
fn cap_boundary_vertex_exists(
    target: &Brep,
    rolled: FaceId,
    end_face: FaceId,
    point: Point3,
    tol: f64,
) -> Result<bool> {
    for boundary in crate::topology::face::p4::edges(target, rolled, None, false, None)? {
        if !edge::faces(target, boundary, None)?.contains(&end_face) {
            continue;
        }
        let (start, end) = edge::start_end_vertices(target, boundary)?;
        for vertex in [start, end].into_iter().flatten() {
            if target.vertex(vertex)?.point.distance(point) <= tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Two cap edges sharing the seam event. Each is intersected on its own support;
/// the original side edge identifies the end face for both requests.
#[allow(clippy::too_many_arguments)]
fn split_rolled_cap(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    original: EdgeId,
    ends: [VertexId; 2],
    split: (Point3, FaceId, FaceId),
    rail_at_start: bool,
) -> Result<[EdgeId; 2]> {
    let (point, old, rolled) = split;
    let middle = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
        point,
        tolerance: 0.0,
        ..Vertex::default()
    })?;
    pseudo.insert_fillet_vertex(middle, FilletVertex::new(k, Some(corner)));
    let record = pseudo.fillet_vertex_mut(middle)?;
    record.set_point_class(PointClassType::Face, Some(EntityRef::Face(old)));
    record.set_fillet_vertex_type(FilletVertexType::Precomputed);
    record.set_status(FilStatus::Processed);
    let [start, end] = ends;
    let first = pseudo.make_fillet_edge(Some(start), Some(middle), Some(corner))?;
    let second = pseudo.make_fillet_edge(Some(middle), Some(end), Some(corner))?;
    let faces = if rail_at_start {
        [rolled, old]
    } else {
        [old, rolled]
    };
    for (edge, face) in [first, second].into_iter().zip(faces) {
        let record = pseudo.fillet_edge_mut(edge)?;
        record.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
        record.set_original_edge(Some(original));
        record.set_original_face(Some(face));
    }
    Ok([first, second])
}

/// How far from a straight line a spline may be for [`notch_split`] to take it as one, as a share of
/// the tolerance: over the rounding of a part far from the origin, and under what the split feels.
const STRAIGHT: f64 = 1e-3;

/// Not upstream (#34108): an End whose two side edges lie on two end faces F0 and F1 (the faces
/// across them from the blend) that meet at the vertex along a third edge N, a straight notch
/// edge leaving the vertex away from the blend: a step's wall that turns from a plane into a
/// groove (or a bulge) right at the end of a round's edge. Neither face holds the other side
/// edge, so no one end face takes the cap: the rib runs on F0 from rail 0 to S, where it
/// crosses N's line continued past the vertex, and on F1 from S to rail 1; the cap is split
/// along N's line from S to the vertex ([`SeamEnd`] with the vertex as its seam point, F1 as
/// its wall). S is where the round's surface meets that line: the ball's section through
/// it, solved along the filleted edge ([`edge_section`]), with S on the section's arc between
/// its contacts. N may also be curved, where F0 and F1 are planes, cylinders, cones, spheres or
/// tori (two round walls crossing in a mitre): it runs on past the vertex as those surfaces'
/// intersection ([`NotchLine`]), and the cap is split along that. A variable round's S is on
/// the envelope of its balls. `None` wherever the geometry is not this one (the
/// caller's picks then decide, as before). A concave round (#41234) ends the same way where N
/// continued runs along the filleted edge, so the round crosses it within the edge's run: both
/// end faces run on under the material it adds. Where N leaves away from the edge, its End keeps
/// its one face (#3330).
///
/// With `run_on` the section may also stand past the edge's end at the vertex, for a concave round
/// of constant radius whose N leaves square to the edge or nearly so, as where a loft's twisted
/// bottom meets the flat bottom of the part it joins (#42457). It is then solved on the faces and
/// the straight edge run on past their ends, as the trace runs them on, and only where neither end
/// face alone ends both rails ([`ridge::ends_on_both`]).
///
/// The last value is how far past the vertex the end faces are needed, 0 without `run_on`.
///
/// # Errors
/// Those of the topology walks, the evaluations and the section solves.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // one solve: topology, then a two-unknown Newton step
fn notch_split(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    filleted: EdgeuseId,
    vertex: VertexId,
    sides: [EdgeuseId; 2],
    run_on: bool,
    tol: f64,
) -> Result<Option<(SeamEnd, FaceId, EdgeId, f64)>> {
    let linear = solver.base().fillet_surface_generator().map(
        crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type,
    ) == Some(crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType::Linear);
    let variable = matches!(solver, SolverObject::VariableRadius(_));
    let (a, b) = match &*solver {
        SolverObject::ConstantRadius(cr) => (cr.fillet_radius(0)?, cr.fillet_radius(1)?),
        SolverObject::VariableRadius(vr) if !linear => {
            let r = variable_radius_at_vertex(target, filleted, vr, vertex)?;
            (r, r)
        }
        _ => return Ok(None),
    };
    let r = a.max(b);
    if (!linear && a.to_bits() != b.to_bits())
        || !(a > tol && b > tol && a.is_finite() && b.is_finite() && tol > 0.0)
    {
        return Ok(None);
    }
    let (Some(f0), Some(f1)) = (eu1::face(target, sides[0])?, eu1::face(target, sides[1])?) else {
        return Ok(None);
    };
    let (Some(e0), Some(e1), Some(ef)) = (
        eu1::edge(target, sides[0])?,
        eu1::edge(target, sides[1])?,
        eu1::edge(target, filleted)?,
    ) else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let concave = crate::blend::fillet_solver::p5::is_concave_edge(k, target, ef)?;
    // N: the one other edge at the vertex between F0 and F1
    let mut notch = None;
    for x in crate::topology::vertex::edges(target, vertex, None)? {
        if x == e0 || x == e1 || x == ef || edge::is_closed(target, x)? {
            continue;
        }
        let faces = edge::faces(target, x, None)?;
        let between =
            matches!(faces.as_slice(), [p, q] if (*p == f0 && *q == f1) || (*p == f1 && *q == f0));
        if between {
            if notch.is_some() {
                return Ok(None);
            }
            notch = Some(x);
        }
    }
    let Some(notch) = notch else {
        return Ok(None);
    };
    // (a loft's rail is a spline, straight where the loft is ruled)
    let straight = match edge::curve(target, notch)? {
        Some(curve) if concave => is_straight(curve, STRAIGHT * tol)?,
        curve => matches!(curve.map(Curve::kind), Some(CurveKind::Line(_))),
    };
    let far = if edge::start_vertex(target, notch)? == Some(vertex) {
        edge::end_vertex(target, notch)?
    } else {
        edge::start_vertex(target, notch)?
    };
    let Some(far) = far.filter(|&f| f != vertex) else {
        return Ok(None);
    };
    let at = target.vertex(vertex)?.point;
    let line = if straight {
        (at - target.vertex(far)?.point)
            .unitize()
            .ok()
            .map(|out| NotchLine {
                at,
                out,
                walls: None,
            })
    } else {
        NotchLine::curved(k, target, [f0, f1], notch, vertex, 4.0 * r, tol)?
    };
    let Some(line) = line else {
        return Ok(None);
    };
    let out = line.out;
    // whether N continued crosses the round past the edge's end at the vertex, not along it
    let beyond = tangent_leaving(k, target, ef, vertex)?.is_some_and(|into| out.dot(into) < 0.0);
    // A concave blend's End, a round's or a chamfer's (#41791), keeps its cap on one face,
    // extended, unless N continued advances into the filleted edge's run: under an overhang it
    // does not (#3330)
    let into = if concave {
        // (of length 1: the crossing's station is measured along it below)
        let Some(into) = tangent_leaving(k, target, ef, vertex)?.and_then(|t| t.unitize().ok())
        else {
            return Ok(None);
        };
        if run_on {
            None
        } else if out.dot(into) <= 0.0 {
            return Ok(None);
        } else {
            Some(into)
        }
    } else {
        None
    };
    let mut needed = 0.0;
    if run_on {
        if !concave || linear || variable {
            return Ok(None);
        }
        let Some(reach) = ridge::ends_on_both(k, target, filleted, sides, vertex, -out, r, tol)?
        else {
            return Ok(None);
        };
        needed = reach;
    }
    // the filleted edge's parameter at the vertex
    let mut interval = edge::interval(target, ef)?;
    let mut t_v = if edge::start_vertex(target, ef)? == Some(vertex) {
        interval.min()
    } else if edge::end_vertex(target, ef)? == Some(vertex) {
        interval.max()
    } else {
        return Ok(None);
    };
    let Some(mut curve) = edge::curve(target, ef)?.cloned() else {
        return Ok(None);
    };
    // the section may stand past the edge's end, where a spline stops and its line runs on
    let straight_edge = is_straight(&curve, STRAIGHT * tol)?;
    if run_on && straight_edge {
        let [Some(start), Some(end)] = [
            edge::start_vertex(target, ef)?,
            edge::end_vertex(target, ef)?,
        ] else {
            return Ok(None);
        };
        let line = create_line_segment(target.vertex(start)?.point, target.vertex(end)?.point)?;
        curve = Curve::from(line);
        interval = curve.natural_interval();
        t_v = if start == vertex {
            interval.min()
        } else {
            interval.max()
        };
    }
    let ops: &mut dyn FilletSolverOps = match solver {
        SolverObject::ConstantRadius(cr) => cr.as_mut(),
        SolverObject::VariableRadius(vr) => vr.as_mut(),
        _ => return Ok(None),
    };
    let (Some(first), Some(second)) = (ops.solver().surface(0)?, ops.solver().surface(1)?) else {
        return Ok(None);
    };
    let mut domains = [
        first
            .surface
            .base_surface()
            .natural_uv_domain_with_nurb(k)?,
        second
            .surface
            .base_surface()
            .natural_uv_domain_with_nurb(k)?,
    ];
    if run_on {
        let bases = [
            first.surface.base_surface().clone(),
            second.surface.base_surface().clone(),
        ];
        for (base, domain) in bases.iter().zip(domains.iter_mut()) {
            ops.setup_offset_extension(k, base, domain)?;
        }
    }
    // a contact on a face, past the face's own end on the surface its offset runs on along
    let contact = |slot: &OffsetSurface, uv: Point2| {
        if run_on {
            slot.base_point_extending_for_call(k, uv)
        } else {
            slot.base_surface().evaluate_point(k, uv)
        }
    };
    // the ball's section at the edge's parameter t: its centre and its two contacts
    let mut section_at = |t: f64| -> Result<Option<[Point3; 3]>> {
        let Some(section) = edge_section(&mut *ops, k, target, &curve, t, &domains)? else {
            return Ok(None);
        };
        let (Some(s0), Some(s1)) = (ops.solver().surface(0)?, ops.solver().surface(1)?) else {
            return Ok(None);
        };
        let (uv0, uv1) = (
            section.uv_pos(SrfIndex::First),
            section.uv_pos(SrfIndex::Second),
        );
        let c = s0.surface.surface.evaluate_point(k, uv0)?;
        let p0 = contact(&s0.surface.surface, uv0)?;
        let p1 = contact(&s1.surface.surface, uv1)?;
        // (a variable round's ball there has its own radius)
        let ball = if variable {
            (c.distance(p0) - c.distance(p1)).abs() <= tol
        } else {
            (c.distance(p0) - a).abs() <= tol && (c.distance(p1) - b).abs() <= tol
        };
        Ok(ball.then_some([c, p0, p1]))
    };
    // the start: u where N's line meets the cross-section (ball or chord) at the vertex
    let Some([c, p0, p1]) = section_at(t_v)? else {
        return Ok(None);
    };
    let mut u = if linear {
        let Ok(m) = (p0 - c).cross(p1 - c).unitize() else {
            return Ok(None);
        };
        let Ok(chord_n) = m.cross(p1 - p0).unitize() else {
            return Ok(None);
        };
        let denom = out.dot(chord_n);
        if denom.abs() <= EFF_ZERO {
            return Ok(None);
        }
        let u0 = (p0 - at).dot(chord_n) / denom;
        if !(u0 > 0.0 && u0.is_finite()) {
            return Ok(None);
        }
        u0
    } else {
        let w = at - c;
        let (half_b, cc) = (w.dot(out), w.dot(w) - r * r);
        let disc = half_b * half_b - cc;
        if disc < 0.0 {
            return Ok(None);
        }
        let roots = [-half_b - disc.sqrt(), -half_b + disc.sqrt()];
        let Some(u0) = roots.into_iter().filter(|&u| u > 0.0).reduce(f64::min) else {
            return Ok(None);
        };
        u0
    };
    // F(t, u): N's point at u past the vertex in the section's plane at t, on the circle (round)
    // or on the chord between p0 and p1 (chamfer)
    let residual = |[c, p0, p1]: [Point3; 3], q: Point3| -> Option<[f64; 2]> {
        let m = (p0 - c).cross(p1 - c).unitize().ok()?;
        if linear {
            let chord_n = m.cross(p1 - p0).unitize().ok()?;
            Some([(q - p0).dot(m), (q - p0).dot(chord_n)])
        } else {
            Some([(q - c).dot(m), q.distance(c) - r])
        }
    };
    let scale = interval.max() - interval.min();
    // a variable round is the envelope of its balls |q - c(t)| = r(t): q is on the ball at t and
    // on the plane (q - c) . c' + r r' = 0, where the ball leaves its neighbours (c' and r' by
    // central differences, exact between planes for a law linear along the edge)
    let step = scale * 1e-4;
    let mut residual_at = |t: f64, u: f64| -> Result<Option<[f64; 2]>> {
        let Some(q) = line.point(k, u)? else {
            return Ok(None);
        };
        let Some(ball) = section_at(t)? else {
            return Ok(None);
        };
        if !variable {
            return Ok(residual(ball, q));
        }
        // (both samples on t's own side of the edge's end at the vertex, across which the rate
        // may jump: past it the law runs on by its own rule)
        let (mut lo, mut hi) = (t - step, t + step);
        if t_v == interval.max() {
            if beyond {
                lo = lo.max(t_v);
            } else {
                hi = hi.min(t_v);
            }
        } else if beyond {
            hi = hi.min(t_v);
        } else {
            lo = lo.max(t_v);
        }
        let (Some([c0, p0, _]), Some([c1, p1, _])) = (section_at(lo)?, section_at(hi)?) else {
            return Ok(None);
        };
        let [c, p, _] = ball;
        let rate = c1 - c0;
        let length = rate.length();
        if hi <= lo || length <= EFF_ZERO {
            return Ok(None);
        }
        let rr = c.distance(p);
        Ok(Some([
            ((q - c).dot(rate) + rr * (c1.distance(p1) - c0.distance(p0))) / length,
            q.distance(c) - rr,
        ]))
    };
    let mut t = t_v;
    let (mut dt, du) = (scale.abs().max(r) * 1e-7, r * 1e-7);
    if run_on && !straight_edge && t_v >= interval.max() {
        // (a curved edge stops at its end, so the difference is taken into it)
        dt = -dt;
    }
    let mut converged = false;
    for _ in 0..30 {
        let Some(f) = residual_at(t, u)? else {
            return Ok(None);
        };
        // (a curved notch's points and a variable round's rates are solved to rounding of the
        // part's coordinates, not of the radius)
        let small = if variable || line.walls.is_some() {
            1e-3 * tol
        } else {
            1e-13 * r
        };
        if f[0].abs() <= small && f[1].abs() <= small {
            converged = true;
            break;
        }
        let (Some(ft), Some(fu)) = (residual_at(t + dt, u)?, residual_at(t, u + du)?) else {
            return Ok(None);
        };
        let j = [
            [(ft[0] - f[0]) / dt, (fu[0] - f[0]) / du],
            [(ft[1] - f[1]) / dt, (fu[1] - f[1]) / du],
        ];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if det.abs() <= EFF_ZERO {
            return Ok(None);
        }
        t -= (f[0] * j[1][1] - f[1] * j[0][1]) / det;
        u -= (j[0][0] * f[1] - j[1][0] * f[0]) / det;
        if !(t.is_finite() && u.is_finite()) {
            return Ok(None);
        }
    }
    let Some([c, p0, p1]) = section_at(t)? else {
        return Ok(None);
    };
    let Some(split) = line.point(k, u)? else {
        return Ok(None);
    };
    // past the vertex, within the section's reach, strictly between the contacts: at a contact
    // N's line runs on the blend's own face (a rib's slope meeting a block's front, the
    // Roll-over's notch), which is no crossing of two end faces
    let on_section = if linear {
        let d = p1 - p0;
        let d2 = d.dot(d);
        let frac = if d2 > 0.0 {
            (split - p0).dot(d) / d2
        } else {
            -1.0
        };
        frac > 0.0 && frac < 1.0 && split.distance(p0) > tol && split.distance(p1) > tol
    } else {
        let (a0, a1, q) = (p0 - c, p1 - c, split - c);
        let n = a0.cross(a1);
        // (N on the blend's own face only touches the round, at the contact: an error `e` of the
        // centre or of the solve moves S along the arc by sqrt(2 r e), microns for 1e-12. So S is
        // told from the contact by its height over the face's tangent plane there, which that
        // error does not magnify, and not by its distance from the contact)
        let clear = |contact: Point3, arm: Vec3| -> bool {
            arm.unitize()
                .is_ok_and(|up| (contact - split).dot(up) > tol)
        };
        a0.cross(q).dot(n) > 0.0 && q.cross(a1).dot(n) > 0.0 && clear(p0, a0) && clear(p1, a1)
    };
    let reach = if linear {
        4.0 * r.max(p0.distance(p1))
    } else {
        4.0 * r
    };
    if !(converged && u > tol && u < reach && on_section) {
        return Ok(None);
    }
    if run_on {
        // the crossing's section stands near the vertex and does not pass the edge's other end
        let station = curve.evaluate_point(k, t)?;
        let past_the_other_end = if t_v <= interval.min() {
            t >= interval.max()
        } else {
            t <= interval.min()
        };
        if station.distance(at) > reach || past_the_other_end {
            return Ok(None);
        }
    }
    if let Some(into) = into {
        // the crossing's section stands inside the edge's run
        let station = curve.evaluate_point(k, t)?;
        if (station - at).dot(into) <= tol || t <= interval.min() || t >= interval.max() {
            return Ok(None);
        }
    }
    Ok(Some((
        SeamEnd {
            vertex,
            at,
            wall: f1,
            split,
        },
        f0,
        e0,
        needed,
    )))
}

/// The notch edge N of [`notch_split`] run on past its vertex.
struct NotchLine {
    /// The vertex.
    at: Point3,
    /// The unit direction N leaves the part in there.
    out: Vec3,
    /// The two end faces' surfaces continued, where N is not straight.
    walls: Option<[Surface; 2]>,
}

impl NotchLine {
    /// N curved, on the two `faces` continued as far as `reach` from the vertex. `None` where a
    /// surface does not continue exactly, or the two touch at the vertex.
    fn curved(
        k: &Kernel,
        target: &Brep,
        faces: [FaceId; 2],
        notch: EdgeId,
        vertex: VertexId,
        reach: f64,
        tol: f64,
    ) -> Result<Option<Self>> {
        let at = target.vertex(vertex)?.point;
        let Some(out) =
            tangent_leaving(k, target, notch, vertex)?.and_then(|away| (-away).unitize().ok())
        else {
            return Ok(None);
        };
        let mut corners = vec![at];
        for i in 0..8_u8 {
            let side = |bit: u8| if i & bit == 0 { -reach } else { reach };
            corners.push(at + Vec3::new(side(1), side(2), side(4)));
        }
        let mut walls = Vec::with_capacity(2);
        for f in faces {
            let plane = target
                .face(f)?
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            let continued = continued_surface(k, target, f, &corners, tol)?;
            if !(continued.exact || plane) {
                return Ok(None);
            }
            walls.push(continued.surface);
        }
        let Ok(walls) = <[Surface; 2]>::try_from(walls) else {
            return Ok(None);
        };
        let line = Self {
            at,
            out,
            walls: Some(walls),
        };
        // (on both surfaces at the vertex, and crossing there)
        Ok(line
            .point(k, 0.0)?
            .is_some_and(|p| p.distance(at) <= tol)
            .then_some(line))
    }

    /// N's point at the height `u` past the vertex along `out`: on a curved N, Newton from the
    /// tangent on the two surfaces' tangent planes at the point's feet. `None` where it does not
    /// converge.
    fn point(&self, k: &Kernel, u: f64) -> Result<Option<Point3>> {
        let mut p = self.at + self.out * u;
        let Some(walls) = &self.walls else {
            return Ok(Some(p));
        };
        let size = p.x.abs().max(p.y.abs()).max(p.z.abs()).max(1.0);
        for _ in 0..30 {
            let mut planes = [(Vec3::ZERO, 0.0); 2];
            for (plane, wall) in planes.iter_mut().zip(walls) {
                let drop = wall.drop_point::<crate::surface::surface::p4::NoObject>(
                    k,
                    p,
                    &wall.natural_uv_domain_with_nurb(k)?,
                    &crate::surface::surface::p5::DropPointOptions::default(),
                )?;
                if !drop.success {
                    return Ok(None);
                }
                let foot = wall.evaluate_point(k, drop.result_uv)?;
                let Ok(n) = wall
                    .evaluate_normal(
                        k,
                        drop.result_uv,
                        crate::nurbs::knots::Side::Left,
                        crate::nurbs::knots::Side::Left,
                    )?
                    .unitize()
                else {
                    return Ok(None);
                };
                *plane = (n, (foot - p).dot(n));
            }
            let [(n0, d0), (n1, d1)] = planes;
            let d2 = u - (p - self.at).dot(self.out);
            let across = n0.cross(n1);
            let det = across.dot(self.out);
            if det.abs() <= 1e-6 {
                return Ok(None);
            }
            let step =
                (n1.cross(self.out) * d0 + self.out.cross(n0) * d1 + across * d2) * (1.0 / det);
            p += step;
            if step.length() <= 1e-12 * size {
                return Ok(Some(p));
            }
            if !step.length().is_finite() {
                return Ok(None);
            }
        }
        Ok(None)
    }
}

/// The live objects of the end of `SmFilletNx1Corner::MakeCornerTopology`.
pub(crate) struct Nx1End<'a> {
    pub k: &'a Kernel,
    pub target: &'a mut Brep,
    pub pseudo: &'a mut FilletBrep,
    pub corner: FilletCornerId,
    pub solver: &'a mut SolverObject,
    pub extended_surfaces: &'a mut BTreeMap<FaceId, Surface>,
    pub topo_edges: &'a mut Vec<Option<FilletObject>>,
    pub geometry: FilletGeomId,
    pub filleted: EdgeuseId,
    pub vertex: VertexId,
    pub total: usize,
    pub mixed: bool,
    pub same: [bool; 2],
    /// Each side edge that is a tangent seam separated from the other side edge by a face
    /// between them (#2843): the end face is picked from the other side edge.
    pub seam_side: [bool; 2],
    /// `bTangentSide` (the fork's tangency-labs/smlib@856b54e): each side edge that is a
    /// tangent seam the rail on its side crosses; `false` without WR-600's fix.
    pub tangent_side: [bool; 2],
    pub sides: [EdgeuseId; 2],
    pub end_face: Option<FaceId>,
    pub extend_edge: Option<EdgeId>,
    /// Not upstream: each rail rolled onto a face whose foot edge turns back at the rolled-over
    /// edge's vertex ([`TurnedBack`]); `None` for every other rail.
    pub turned_back: [Option<TurnedBack>; 2],
    /// Where the end face stops at that rail's side edge's far vertex, the point of the round's
    /// end there and the rail's end ([`PastEnd::short`]); `None` for every other rail.
    pub short_end: [Option<[Point3; 2]>; 2],
    /// Largest distance past its side edge's far vertex reached by a [`TurnedBack`] rail from
    /// [`rail_passes_side_edge_end`] (`0.0` when none).
    pub turned_back_past: f64,
}

/// A candidate end face of an `NByOne` corner: the face across side edge use `side` (0 or 1
/// of the pair passed) from the blend.
struct AcrossFace {
    side: usize,
    face: FaceId,
}

/// The unit tangent of `e`'s curve at its end on `vertex`, pointing away from it.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge without a curve; those of the evaluation.
fn tangent_leaving_vertex(k: &Kernel, target: &Brep, e: EdgeId, vertex: VertexId) -> Result<Vec3> {
    let curve = need(edge::curve(target, e)?, "side edge without curve")?;
    let ivl = edge::interval(target, e)?;
    let at_start = edge::start_vertex(target, e)? == Some(vertex);
    let t = if at_start { ivl.min() } else { ivl.max() };
    let d = need(
        curve.evaluate(k, t, 1, true, true)?.get(1).copied(),
        "edge without derivative",
    )?;
    let d = if at_start { d } else { -d };
    d.unitize()
}

/// Of the faces across the two side edge uses `sides` from the blend on `filleted`, at a
/// corner of four edges, the one the blended edge crosses most squarely at `vertex`. Each
/// such face holds its side edge and the corner's fourth edge (the edge between the two
/// faces), so its normal there is the cross product of their tangents. `None` where the
/// corner has not four edges, a face is missing, or a normal cannot be found.
///
/// # Errors
/// Those of the topology lookups and curve evaluations.
fn squarest_end_face(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeuseId,
    sides: [EdgeuseId; 2],
    vertex: VertexId,
) -> Result<Option<AcrossFace>> {
    let blended = need(
        eu1::edge(target, filleted)?,
        "filleted edge use without edge",
    )?;
    let mut side_edges = [blended; 2];
    for (slot, &side) in side_edges.iter_mut().zip(sides.iter()) {
        *slot = need(eu1::edge(target, side)?, "side edge use without edge")?;
    }
    let at_vertex = crate::topology::vertex::edges(target, vertex, None)?;
    let mut rest = at_vertex
        .iter()
        .copied()
        .filter(|&e| e != blended && !side_edges.contains(&e));
    let (Some(middle), None) = (rest.next(), rest.next()) else {
        return Ok(None);
    };
    if at_vertex.len() != 4 {
        return Ok(None);
    }
    let along = tangent_leaving_vertex(k, target, blended, vertex)?;
    let t_mid = tangent_leaving_vertex(k, target, middle, vertex)?;
    let mut best: Option<(f64, AcrossFace)> = None;
    for (i, (&side, &e)) in sides.iter().zip(side_edges.iter()).enumerate() {
        let near = eu1::face(target, side)?;
        let face = if super::is_fillet_side_face(target, filleted, near)? {
            eu1::face(target, super::radial(target, side)?)?
        } else {
            near
        };
        let Some(face) = face else {
            return Ok(None);
        };
        let t_side = tangent_leaving_vertex(k, target, e, vertex)?;
        let Ok(normal) = t_side.cross(t_mid).unitize() else {
            return Ok(None);
        };
        let square = along.dot(normal).abs();
        if square.is_nan() {
            return Ok(None);
        }
        if best.as_ref().is_none_or(|(b, _)| square > *b) {
            best = Some((square, AcrossFace { side: i, face }));
        }
    }
    Ok(best.map(|(_, a)| a))
}

/// Not upstream: at a multi-neighbour end, the rail on side `pair[1]` (the other side
/// edge use) that ends where it crosses its side edge is made to end on `end_face`'s
/// extended surface instead ([`FilletVertexType::RailXExtendedEdgeuse`]) when that edge
/// leaves `vertex` off the end face's surface: its crossing is then off the end face, which
/// the cap lies on. `pair[0]` is the picked side edge use, whose edge the end face holds.
/// `vertices` holds the two rail-end vertices first, in the order of `sides`.
///
/// # Errors
/// Those of the topology lookups.
#[allow(clippy::too_many_arguments)]
fn rail_ends_on_end_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    vertices: &[VertexId],
    sides: &mut [EdgeuseId; 2],
    turned_back: [Option<TurnedBack>; 2],
    pair: [EdgeuseId; 2],
    end_face: Option<FaceId>,
    filleted: EdgeuseId,
    vertex: VertexId,
    tangency_tol_radians: f64,
) -> Result<()> {
    let [pick, other] = pair;
    let Some(rail) = sides.iter().position(|&s| s == other) else {
        return Ok(());
    };
    if turned_back.get(rail).copied().flatten().is_some() {
        return Ok(());
    }
    let Some(&fv) = vertices.get(rail) else {
        return Ok(());
    };
    if pseudo.fillet_vertex(fv)?.fillet_vertex_type() != FilletVertexType::RailXEdgeuse {
        return Ok(());
    }
    // the picked edge's use on the end face, whose normal at the vertex is the end face's
    let on_end = if eu1::face(target, pick)? == end_face {
        pick
    } else {
        let across = super::radial(target, pick)?;
        if eu1::face(target, across)? != end_face {
            return Ok(());
        }
        across
    };
    let tol_deg = crate::math::rad_to_deg(tangency_tol_radians);
    if edge_leaves_in_face(k, target, on_end, other, vertex, tol_deg)? {
        return Ok(());
    }
    pseudo
        .fillet_vertex_mut(fv)?
        .set_fillet_vertex_type(FilletVertexType::RailXExtendedEdgeuse);
    // the cap's edge from the rail's end runs on the rail's face, as at a side of the
    // blend's convexity: the side's use on the blend's face
    if !super::is_fillet_side_face(target, filleted, eu1::face(target, other)?)? {
        if let Some(slot) = sides.get_mut(rail) {
            *slot = super::radial(target, other)?;
        }
    }
    Ok(())
}

/// The gap checks `SmFilletNx1Corner::MakeCornerTopology` ends with when the end face
/// of a mixed-convexity corner connects to more than the fillet surface and one other
/// face: `CalcCornerVertGeom`, `CalcCornerEdgeGeom` of the two new side edges (statuses
/// ignored) and, when the end face's extended surface was kept, its
/// `SimpleCoincidenceChecker` against the other side edge, clearing
/// `m_bExtendedSurfacePatch` when they are not coincident (not upstream: only where a cap
/// edge runs along the other side edge; the cap meets it only at the vertex otherwise,
/// solidcore#3330). The caller runs them right
/// after the topology returns, before anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nx1GapCheck {
    /// `pNewFilletEdge1` (rail-1 vertex side, along `pEU[0]`).
    pub edge1: EdgeId,
    /// `pNewFilletEdge2` (rail-2 vertex side, along `pEU[1]`).
    pub edge2: EdgeId,
    /// The end face whose new extended surface stayed in the extended-surface map
    /// (`pNewExtendSurface` not NULL), if any.
    pub extended_face: Option<FaceId>,
    /// `pOtherSideEdgeuse`.
    pub other_side_edgeuse: Option<EdgeuseId>,
}

/// Not upstream: an End at a vertex of four edges where one side edge is a tangent seam
/// between the blend's face G and a wall W, the other side edge lies between the blend's
/// other face F and an end face E, and the fourth edge is E's edge on W. So a chamfer on an
/// arc that runs on tangent into a straight wall ends, where an earlier chamfer took the
/// wall's top edge off exactly up to the arc: that chamfer's face is E, its top edge F's side
/// edge. The end face is E (the rail on F ends on it, where F's side edge crosses the rail),
/// not F, which the side edge's use there lies on: taken as the end face, the rail lay in it
/// and its end was found at the rail's own start, off the part. The rail on G ends on the
/// seam. Past the seam the blend meets W only at that rail end, so the rib and the cap are
/// not on E's surface: the End is square, on the plane through the vertex and both rail ends
/// (every edge of the cap lies on it: the rib, F's side edge and the seam), and the cap is
/// that plane's.
#[derive(Debug, Clone, Copy)]
struct SquareEndPastSeam {
    /// E.
    end_face: FaceId,
    /// The side edge use on F (whose radial is on E).
    pick: EdgeuseId,
    /// W.
    wall: FaceId,
    /// E's edge on W, the fourth edge at the vertex.
    middle: EdgeId,
}

/// The [`SquareEndPastSeam`] at `vertex`, `None` wherever the corner is not that one.
///
/// # Errors
/// Those of the topology lookups.
#[allow(clippy::too_many_arguments)] // the corner's end as `finish_nx1_end` holds it
fn square_end_past_seam(
    target: &Brep,
    filleted: EdgeuseId,
    vertex: VertexId,
    mixed: bool,
    total: usize,
    end_face: Option<FaceId>,
    seam_side: [bool; 2],
    sides: [EdgeuseId; 2],
) -> Result<Option<SquareEndPastSeam>> {
    if !mixed || total != 4 || end_face.is_some() || seam_side[0] == seam_side[1] {
        return Ok(None);
    }
    let [first, second] = sides;
    if face_by_two_edgeuses(target, Some(first), Some(second), None)?.is_some() {
        return Ok(None);
    }
    let (pick, seam) = if seam_side[1] {
        (first, second)
    } else {
        (second, first)
    };
    // F's side edge: its use on F, the end face E across it
    if !super::is_fillet_side_face(target, filleted, eu1::face(target, pick)?)? {
        return Ok(None);
    }
    let Some(e_face) = eu1::face(target, super::radial(target, pick)?)? else {
        return Ok(None);
    };
    // the seam: G on one side, W on the other
    let near = eu1::face(target, seam)?;
    let w_face = if super::is_fillet_side_face(target, filleted, near)? {
        eu1::face(target, super::radial(target, seam)?)?
    } else {
        near
    };
    let Some(w_face) = w_face else {
        return Ok(None);
    };
    if w_face == e_face || super::is_fillet_side_face(target, filleted, Some(w_face))? {
        return Ok(None);
    }
    // the fourth edge is E's edge on W
    let blended = edge_of(target, filleted)?;
    let side_edges = [edge_of(target, first)?, edge_of(target, second)?];
    let at_vertex = crate::topology::vertex::edges(target, vertex, None)?;
    let mut rest = at_vertex
        .iter()
        .copied()
        .filter(|&e| e != blended && !side_edges.contains(&e));
    let (Some(middle), None) = (rest.next(), rest.next()) else {
        return Ok(None);
    };
    let faces = edge::faces(target, middle, None)?;
    if faces.len() != 2 || !faces.contains(&e_face) || !faces.contains(&w_face) {
        return Ok(None);
    }
    Ok(Some(SquareEndPastSeam {
        end_face: e_face,
        pick,
        wall: w_face,
        middle,
    }))
}

/// Not upstream: the End past a tangent seam ([`SquareEndPastSeam`]) of a chamfer (a linear
/// section) whose end face E and wall W are planes runs on into E. The chamfer's face is
/// continued past its rib along the blended edge's direction at the vertex (which lies in W,
/// tangent to the rail's face across the seam) until it meets E: the cap is the triangle of
/// that continuation between the rib, W and E. Its corner `on_edge` is where the line from
/// the rail's end on the seam (`wall_end`) along that direction meets E, on E's edge on W;
/// the cap's edges from there are straight, `on_wall` in W, `on_end_face` in E. So the
/// earlier chamfer's face is met along one edge, with no step where the chamfer stops.
#[derive(Debug, Clone, Copy)]
pub struct RunsIntoEndFace {
    /// E.
    pub end_face: FaceId,
    /// E's edge on W, which `on_edge` lies on.
    pub middle: EdgeId,
    /// The unit direction the chamfer runs on in, past the vertex.
    pub outward: Vec3,
    /// The rail's end on the seam.
    pub wall_end: VertexId,
    /// The cap's corner on `middle`.
    pub on_edge: VertexId,
    /// The cap's edge in W, between `wall_end` and `on_edge`.
    pub on_wall: EdgeId,
    /// The cap's edge in E, between `on_edge` and the other rail's end.
    pub on_end_face: EdgeId,
}

impl FilletCorner {
    /// Places this corner's [`RunsIntoEndFace`], if it has one, once the rails' ends are:
    /// its corner on E's edge on W and its two straight edges.
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] where E is not a plane, the run never meets it ahead, or
    /// meets it off E's edge on W; those of the topology and curve operations.
    pub(crate) fn place_run_into_end_face(
        &self,
        target: &Brep,
        pseudo: &mut FilletBrep,
    ) -> Result<()> {
        let Some(run) = self.runs_into_end_face else {
            return Ok(());
        };
        let from = pseudo.vertex_point(run.wall_end)?;
        let surface = target.face(run.end_face)?.surface.as_ref().ok_or_else(|| {
            SolidError::blend(OP, BlendFailure::FaceWithoutSurface { face: run.end_face })
        })?;
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Err(run_into(CornerStep::EndFaceRunIntoNotPlane));
        };
        let origin = plane.evaluate_point(Point2::new(0.0, 0.0));
        let normal = plane.evaluate_normal();
        let along = normal.dot(run.outward);
        if along.abs() <= EFF_ZERO {
            return Err(run_into(CornerStep::EndFaceRunIntoParallel));
        }
        let reach = normal.dot(origin - from) / along;
        if reach.is_nan() || reach <= EFF_ZERO {
            return Err(run_into(CornerStep::EndFaceRunIntoNeverMeets));
        }
        let corner_point = from + run.outward * reach;
        // on E's edge on W, between its ends
        let (Some(a), Some(b)) = (
            edge::start_vertex(target, run.middle)?,
            edge::end_vertex(target, run.middle)?,
        ) else {
            return Err(without_vertex(run.middle));
        };
        let (a, b) = (target.vertex(a)?.point, target.vertex(b)?.point);
        let span = b - a;
        let t = (corner_point - a).dot(span) / span.dot(span);
        let off = (a + span * t).distance(corner_point);
        // within the body's tolerance of the edge, plus the rounding of the projection: the
        // corner, the quotient and the foot each carry a few units in the last place of the
        // largest coordinate involved
        let size = [a, b, corner_point]
            .iter()
            .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
            .fold(0.0_f64, f64::max);
        let reach = target.tolerance() + crate::nurbs::math::gamma(16) * size;
        if t.is_nan() || !(0.0..=1.0).contains(&t) || off > reach {
            return Err(run_into(CornerStep::EndFaceRunIntoMeetsOffEdge));
        }
        pseudo.set_vertex_point(run.on_edge, corner_point)?;
        pseudo
            .fillet_vertex_mut(run.on_edge)?
            .set_status(FilStatus::Processed);
        for e in [run.on_wall, run.on_end_face] {
            let (Some(s), Some(t)) = (
                edge::start_vertex(pseudo.brep(), e)?,
                edge::end_vertex(pseudo.brep(), e)?,
            ) else {
                return Err(without_vertex(e));
            };
            let line = crate::curve::line::Line::create_line_segment(
                3,
                pseudo.vertex_point(s)?,
                pseudo.vertex_point(t)?,
                None,
            )?;
            let curve = Curve::from(line);
            let ivl = curve.natural_interval();
            crate::blend::fillet_geom::p4::set_edge_curve(pseudo.brep_mut(), e, Some(curve))?;
            edge::set_interval(pseudo.brep_mut(), e, &ivl)?;
            pseudo.fillet_edge_mut(e)?.set_status(FilStatus::Processed);
        }
        Ok(())
    }
}

fn pseudo_edge(edge: EdgeId) -> FilletObject {
    FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(edge))
}

impl FilletCorner {
    /// Not upstream (#10876): the Roll-over's End across the cliff's tangent seam
    /// ([`crate::blend::blend_corner::rollover::seam_end`]) for the second pass's corner at V
    /// (`self.roll_over`): a mixed corner, one side a tangent seam the rail on B1 crosses (its
    /// end face the cliff's face across that seam), the other side's edge F's edge on E, and
    /// a constant-radius round. `None` for every other corner, and where the geometry is not
    /// the Roll-over's.
    ///
    /// # Errors
    /// Those of [`crate::blend::blend_corner::rollover::seam_end`] and the topology lookups.
    #[allow(clippy::too_many_arguments)] // the end's topology, as `finish_nx1_end` holds it
    fn roll_over_seam_end(
        &self,
        k: &Kernel,
        target: &mut Brep,
        solver: &SolverObject,
        vertex: VertexId,
        mixed: bool,
        tangent_side: [bool; 2],
        sides: [EdgeuseId; 2],
        end_face: Option<FaceId>,
        extend_edge: Option<EdgeId>,
        turned_back: [Option<TurnedBack>; 2],
    ) -> Result<Option<SeamEnd>> {
        let one_tangent = tangent_side[0] != tangent_side[1];
        if !(self.roll_over && mixed && one_tangent && turned_back.iter().all(Option::is_none)) {
            return Ok(None);
        }
        let (Some(end_face), Some(tangent_seam)) = (end_face, extend_edge) else {
            return Ok(None);
        };
        let r2 = match solver {
            SolverObject::ConstantRadius(cr) => {
                let (a, b) = (cr.fillet_radius(0)?, cr.fillet_radius(1)?);
                if a.to_bits() != b.to_bits() {
                    return Ok(None);
                }
                a
            }
            _ => return Ok(None),
        };
        let other = usize::from(tangent_side[0]);
        let side = *need(sides.get(other), "side index")?;
        let Some(side_edge) = eu1::edge(target, side)? else {
            return Ok(None);
        };
        crate::blend::blend_corner::rollover::seam_end(
            k,
            target,
            vertex,
            end_face,
            side_edge,
            tangent_seam,
            r2,
            self.approx_tol_3d,
        )
    }

    /// From the extension distance on: the end rib, its end face, the extended end
    /// surface and, at a mixed-convexity corner, the vertex on the original vertex and
    /// the two side edges joining it to the rail vertices; the gap checks of a
    /// multi-neighbour end face are returned for the caller.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub(crate) fn finish_nx1_end(&mut self, env: Nx1End<'_>) -> Result<Option<Nx1GapCheck>> {
        let Nx1End {
            k,
            target,
            pseudo,
            corner,
            solver,
            extended_surfaces,
            topo_edges,
            geometry,
            filleted,
            vertex,
            total,
            mixed,
            same,
            seam_side,
            tangent_side,
            mut sides,
            mut end_face,
            mut extend_edge,
            turned_back,
            short_end,
            turned_back_past,
        } = env;

        // compute how much to extend the endSurface to make sure it covers the 'hole'
        let mut ext_dist = if mixed {
            find_surface_extension_dist_at_corner(target, filleted, solver, vertex)?
        } else {
            0.0
        };

        // Not upstream (#10876): the Roll-over's second pass's End whose rib runs across the
        // cliff's tangent seam, from the tangent end on the end face to the rail's end on the
        // wall's rim (`rollover::seam_end`)
        let seam = self.roll_over_seam_end(
            k,
            target,
            &*solver,
            vertex,
            mixed,
            tangent_side,
            sides,
            end_face,
            extend_edge,
            turned_back,
        )?;
        // Not upstream (solidcore#3750): a round's End whose end face runs on smoothly into the next
        // face before the rail across from the tangent seam ends: the rib runs from the tangent
        // end on the end face to the seam between the two, and on the next face from there
        let run_on = match (end_face, extend_edge) {
            (Some(end_face), Some(tangent_seam))
                if seam.is_none()
                    && mixed
                    && !self.roll_over
                    && tangent_side[0] != tangent_side[1]
                    && turned_back.iter().all(Option::is_none)
                    && matches!(&*solver, SolverObject::ConstantRadius(_)) =>
            {
                let rail = usize::from(tangent_side[0]);
                // (a failure in this decision leaves the End as it was)
                crate::error::ignored(run_on::run_on_seam(
                    k,
                    target,
                    solver.base(),
                    filleted,
                    vertex,
                    end_face,
                    tangent_seam,
                    *need(sides.get(rail), "side index")?,
                    crate::math::rad_to_deg(self.tangency_tol_radians),
                    self.approx_tol_3d,
                ))?
                .flatten()
                .map(|run_on| (rail, run_on))
            }
            _ => None,
        };
        let seam = match run_on {
            Some((_, run_on)) => {
                let se = run_on.seam;
                // both faces are run on far enough to hold the split
                ext_dist = ext_dist.max(2.0 * se.at.distance(se.split));
                Some(se)
            }
            None => seam,
        };
        // Not upstream (#34108): the End's side edges on two faces meeting at the vertex along
        // a notch edge: the rib is split where it crosses the notch's line, its cap along it.
        // A one-face cap often builds there too, over a notch in the other side's wall (#41234,
        // #41791) or running one rail on past its own end face, so the End is split at once.
        let split_end = seam.is_none()
            && mixed
            && end_face.is_none()
            && !self.roll_over
            && total > 3
            && !tangent_side.contains(&true)
            && !seam_side.contains(&true)
            && !same.contains(&true)
            && turned_back.iter().all(Option::is_none);
        let seam = match seam {
            Some(se) => Some(se),
            None if split_end => {
                let tol = self.approx_tol_3d;
                let mut found =
                    notch_split(k, target, solver, filleted, vertex, sides, false, tol)?;
                if found.is_none() {
                    // (past the faces' ends a solve that fails is one that finds nothing)
                    found = match notch_split(k, target, solver, filleted, vertex, sides, true, tol)
                    {
                        Err(e) if !e.is_cancelled() => None,
                        found => found?,
                    };
                }
                match found {
                    Some((se, face, edge, needed)) => {
                        ext_dist = ext_dist.max(2.0 * needed);
                        end_face = Some(face);
                        extend_edge = Some(edge);
                        Some(se)
                    }
                    None => None,
                }
            }
            None => None,
        };

        // Not upstream: the End past a tangent seam into an end face that meets the wall
        // beyond the seam at the vertex (`square_end_past_seam`) ends on the plane through the
        // vertex and the rail ends. Only a chamfer (a linear section) between planes E and W:
        // a round, or a chamfer between curved faces, keeps the End it had.
        let linear = solver.base().fillet_surface_generator().map(
            crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type,
        ) == Some(crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType::Linear);
        let planar = |f: FaceId| -> Result<bool> {
            Ok(target
                .face(f)?
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))))
        };
        let square_end = if seam.is_none() && linear {
            match square_end_past_seam(
                target, filleted, vertex, mixed, total, end_face, seam_side, sides,
            )? {
                Some(se) if planar(se.end_face)? && planar(se.wall)? => Some(se),
                _ => None,
            }
        } else {
            None
        };
        let mut square_rail = 0;
        if let Some(se) = square_end {
            end_face = Some(se.end_face);
            extend_edge = eu1::edge(target, se.pick)?;
            // F's rail ends where it crosses F's side edge itself (the rail meets the side
            // edge inside it: E's top edge, on E's surface), so the cap's edge from the vertex
            // runs along that edge: not on its continuation, where it would be a second edge
            // over the side edge's own
            let rail = usize::from(se.pick == sides[1]);
            square_rail = rail;
            if let Some(&fv) = self.vertices.get(rail) {
                pseudo
                    .fillet_vertex_mut(fv)?
                    .set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
            }
        }

        let start = self.vertices.first().copied();
        let end = self.vertices.get(1).copied();
        // Not upstream (SolidCraft #15509): neither end face ends both rails, since they meet on
        // a ridge or in a valley that runs on into the blend: the rib and the cap are on both
        // (`ridge`)
        let ridge = if seam.is_none()
            && end_face.is_none()
            && total == 4
            && mixed
            && same == [false, false]
            && tangent_side == [false, false]
            && seam_side == [false, false]
            && turned_back.iter().all(Option::is_none)
        {
            ridge::ridge_end(
                k,
                target,
                solver,
                filleted,
                sides,
                vertex,
                self.approx_tol_3d,
            )?
        } else {
            None
        };
        if let Some(r) = ridge {
            end_face = r.faces.first().copied();
            extend_edge = Some(r.side_edge);
            ext_dist = ext_dist.max(2.0 * r.reach);
        }
        // S, and the faces of the rib's pieces before and after it: at a seam the piece at the
        // tangent end is on the end face, the other on the wall
        let split = match (seam, ridge) {
            // tangent_side[1]: the rib's end is the tangent end, its start on the wall
            (Some(se), _) if tangent_side[1] => {
                Some((se.split, se.wall, [Some(se.wall), end_face]))
            }
            (Some(se), _) => Some((se.split, se.wall, [end_face, Some(se.wall)])),
            (None, Some(r)) => Some((r.split, r.faces[1], r.faces.map(Some))),
            (None, None) => None,
        };
        // the rib, or its two pieces through S
        let mut split_vertex = None;
        // Not upstream (#33644): the rib of an end whose end face stops at a side edge's far
        // vertex W is split where it passes W: from the rail's end to there the round meets the
        // face beyond, not the cap, so that piece is no edge of the cap (`foot_ribs`)
        self.foot_ribs.clear();
        self.foot_ends.clear();
        let mut short_vertices = [None, None];
        if seam.is_none() {
            for ((slot, short), turned) in short_vertices.iter_mut().zip(short_end).zip(turned_back)
            {
                if let (Some([at, rail_end]), Some(turned)) = (short, turned) {
                    *slot = Some(precomputed_vertex(k, pseudo, corner, at)?);
                    self.foot_ends.push((turned.far, rail_end));
                }
            }
        }
        let [short0, short1] = short_vertices;
        let pieces = match split {
            Some((point, wall, [first_face, second_face])) => {
                let fs = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
                    point,
                    tolerance: 0.0,
                    ..Vertex::default()
                })?;
                pseudo.insert_fillet_vertex(fs, FilletVertex::new(k, Some(corner)));
                let record = pseudo.fillet_vertex_mut(fs)?;
                record.set_point_class(PointClassType::Face, Some(EntityRef::Face(wall)));
                record.set_fillet_vertex_type(FilletVertexType::Precomputed);
                record.set_status(FilStatus::Processed);
                split_vertex = Some(fs);
                vec![(start, Some(fs), first_face), (Some(fs), end, second_face)]
            }
            None => vec![(short0.or(start), short1.or(end), None)],
        };
        let mut ribs = Vec::new();
        // the rib's pieces past W, from the rails' ends
        for (from, to) in [(short0.and(start), short0), (short1, short1.and(end))] {
            if from.is_none() || to.is_none() {
                continue;
            }
            let rib = pseudo.make_fillet_edge(from, to, Some(corner))?;
            pseudo
                .fillet_edge_mut(rib)?
                .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
            let primary = need(
                eu1::primary_edgeuse(pseudo.brep(), rib)?,
                "end rib without primary edge use",
            )?;
            pseudo.set_edgeuse_fillet_geom(primary, Some(geometry))?;
            self.foot_ribs.push(rib);
            ribs.push((rib, None));
        }
        for (from, to, face) in pieces {
            let rib = pseudo.make_fillet_edge(from, to, Some(corner))?;
            pseudo
                .fillet_edge_mut(rib)?
                .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
            let primary = need(
                eu1::primary_edgeuse(pseudo.brep(), rib)?,
                "end rib without primary edge use",
            )?;
            pseudo.set_edgeuse_fillet_geom(primary, Some(geometry))?;
            self.edges.push(rib);
            ribs.push((rib, face));
        }

        // In the mixed-cvxty case, pEndFace will be NULL when we arrive here
        // if both side edges have opposite convexity to the filleted edge, or
        // when the side edges lie on different faces at a multi-edge vertex.
        let mut multi_neighbor_end_face = false;
        let mut other_side_edgeuse = None;
        if end_face.is_none() {
            let [first, second] = sides;
            end_face = face_by_two_edgeuses(target, Some(first), Some(second), None)?;
            if end_face.is_none() {
                if total > 3 {
                    if seam_side[0] || seam_side[1] {
                        multi_neighbor_end_face = true;
                        // Pick the end face from the side edge that is not the seam (#2843).
                        let (pick, other) = if seam_side[0] {
                            (second, first)
                        } else {
                            (first, second)
                        };
                        end_face = eu1::face(target, pick)?;
                        extend_edge = eu1::edge(target, pick)?;
                        other_side_edgeuse = Some(other);
                    } else if same[0] || same[1] {
                        // A cusp side edge leaves the vertex along the filleted edge's tangent:
                        // the face between them narrows to a point there and the cliff face
                        // behind the cusp meets the other blend face tangentially, so there is
                        // no valid cap to build (#13156, #14134). Leave the caller's cusp
                        // handler to report NoRoom.
                        if super::cusp_side_edge(k, target, self)?.is_some() {
                            return Err(shape_not_built(OP, CornerShape::EndSideEdgesShareNoFace));
                        }
                        // Use the side edge that is a cliff edge (same == false): its edge use
                        // lies on the end face P, while the same-convexity side's edge use lies
                        // on the fillet's own side face S and its cap edge is OnExtendEdge along
                        // S ∩ P. Setting extend_edge to the cliff edge makes
                        // calc_edge_on_extended_edge intersect S with corner.end_face (P). No
                        // early gap check is run: the extended cap edge lies on extended P by
                        // construction and its rail vertex is computed after the trace.
                        let pick = if same[0] { second } else { first };
                        end_face = eu1::face(target, pick)?;
                        extend_edge = eu1::edge(target, pick)?;
                    } else {
                        multi_neighbor_end_face = true;
                        // Both are cliff edges. The cap lies on the end face's surface
                        // between the end rib and both side edges, so the end face is the
                        // one whose surface holds the other side edge (the gap check asks
                        // that of its extension). Upstream picks the first, which made an
                        // End beside two faces meeting tangentially (a bore's flat wall
                        // and its round bottom) depend on which of them came first round
                        // the vertex: the mirror image built and the part did not (#15768).
                        let (pick, other) =
                            if face_holds_edge(k, target, first, second, self.approx_tol_3d)? {
                                (first, second)
                            } else if face_holds_edge(k, target, second, first, self.approx_tol_3d)?
                            {
                                (second, first)
                            } else {
                                // Neither surface holds the whole other side edge (a wall whose
                                // slanted end overhangs a plate: the plate's corner edge runs on
                                // past the wall's end face, the wall's edge leaves the plate's end
                                // plane). The cap's edge along it, from the vertex to the rail's
                                // end, lies on the end face's surface only if the edge leaves the
                                // vertex in it: on the first face's surface, picked whatever, the
                                // cap was left off the result, refused as no closed solid (#17617,
                                // WR-783). Where both or neither leave so, the first, as upstream.
                                let tol_deg = crate::math::rad_to_deg(self.tangency_tol_radians);
                                if !edge_leaves_in_face(k, target, first, second, vertex, tol_deg)?
                                    && edge_leaves_in_face(
                                        k, target, second, first, vertex, tol_deg,
                                    )?
                                {
                                    (second, first)
                                } else {
                                    (first, second)
                                }
                            };
                        let (mut pick, mut other) = (pick, other);
                        end_face = eu1::face(target, pick)?;
                        // (not upstream) The end face lies across a side edge from the blend.
                        // Where the picked edge use runs on the blend's own face instead (the
                        // rail's face: a slanted side whose top edge meets an upright standing on
                        // the part), the rail lay in the end face's surface, its end was found far
                        // off along it and the corner was refused. The end face is then the face
                        // across one of the two side edges: the one the blended edge crosses most
                        // squarely at the vertex, which closes the blend's section. The face
                        // across the other side can run almost along the blended edge (the
                        // upright's back face, nearly flush with the slanted side), so the rail
                        // would meet it far off.
                        if super::is_fillet_side_face(target, filleted, end_face)? {
                            if let Some(across) =
                                squarest_end_face(k, target, filleted, [pick, other], vertex)?
                            {
                                if across.side == 1 {
                                    core::mem::swap(&mut pick, &mut other);
                                }
                                end_face = Some(across.face);
                            } else {
                                end_face = eu1::face(target, super::radial(target, pick)?)?;
                            }
                        }
                        extend_edge = eu1::edge(target, pick)?;
                        // (not upstream) The rail on the other side ends where it crosses that
                        // side's edge. Where the edge leaves the vertex off the end face's
                        // surface (a slanted side's top edge under an upright standing on the
                        // part, the end face the upright's side), that crossing lies off the end
                        // face, and the cap through it, the vertex and the other rail's end was
                        // left open: the result was refused as not a closed solid. The rail then
                        // ends on the end face's extended surface, as one beside a side edge of
                        // the blend's convexity does.
                        rail_ends_on_end_face(
                            k,
                            target,
                            pseudo,
                            &self.vertices,
                            &mut sides,
                            turned_back,
                            [pick, other],
                            end_face,
                            filleted,
                            vertex,
                            self.tangency_tol_radians,
                        )?;
                        other_side_edgeuse = Some(other);
                    }
                } else {
                    // Invalid brep topology (upstream): at most three edges, whose side edges
                    // share no face, as where an edge meeting the vertex twice is in the ring
                    // once
                    return Err(shape_not_built(OP, CornerShape::EndSideEdgesShareNoFace));
                }
            }
        }
        self.end_face = end_face;
        for &(piece, face) in &ribs {
            pseudo
                .fillet_edge_mut(piece)?
                .set_original_face(face.or(end_face));
        }
        for fs in short_vertices.into_iter().flatten() {
            pseudo
                .fillet_vertex_mut(fs)?
                .set_point_class(PointClassType::Face, end_face.map(EntityRef::Face));
        }
        if square_end.is_some() {
            // its rib and cap are on that plane, not on the end face's surface continued: the
            // rib has no face of the target to be inserted on
            self.extended_surface_patch = false;
            for &(piece, _) in &ribs {
                pseudo.fillet_edge_mut(piece)?.set_original_face(None);
            }
        }

        // compute how much to extend the sideSurface to make sure it covers the 'hole'
        let has_turned_back = turned_back.iter().any(Option::is_some);
        let mut do_extend = extend_edge.is_some() || has_turned_back;
        if ext_dist > EFF_ZERO && !do_extend && matches!(solver, SolverObject::ConstantRadius(_)) {
            ext_dist *= 0.1; // use only a small extension
            do_extend = true; // for constant radius only
        }
        if has_turned_back && turned_back_past > EFF_ZERO {
            let needed = 2.0 * turned_back_past;
            if needed > ext_dist {
                ext_dist = needed;
            }
        }

        // When a surface extension is needed to define the endFace shape,
        // build and save it.
        let mut new_extend_face = None;
        if do_extend {
            let face = need(end_face, "extended end face is null")?;
            // create an extended surface large enough to fill in the endCap requirements
            // At a tangent end the end face is continued as itself: the end rib's shape
            // there depends on how its curvature differs from the rail's face across the
            // seam, which a linear (G1) extension would not keep (tangency-labs/smlib@856b54e).
            let tangent_end = mixed && (tangent_side[0] || tangent_side[1]);
            // A cylindrical end wall is trimmed, not reshaped. This includes an
            // unlabelled rational cylinder: mirroring its circular boundary span
            // would move the neighbouring wall off its original cylinder.
            let end_surface = need(
                target.face(face)?.surface.as_ref(),
                "end face without surface",
            )?;
            let extension = if tangent_end || cylindrical_end_wall(k, end_surface)? {
                crate::surface::extend::Continuity::Natural
            } else {
                crate::surface::extend::Continuity::Tangent
            };
            let tangent_seam = match extend_edge {
                Some(edge)
                    if tangent_end
                        && tangent_side[0] != tangent_side[1]
                        && !has_turned_back
                        && !self.roll_over
                        && seam.is_none()
                        && total == 3
                        && pseudo.geoms().len() == 1
                        && matches!(solver, SolverObject::ConstantRadius(_)) =>
                {
                    let (eu, other) = if tangent_side[0] {
                        (sides[0], sides[1])
                    } else {
                        (sides[1], sides[0])
                    };
                    let other_on_end = match eu1::edge(target, other)? {
                        Some(other) => edge::edgeuse_of_face(target, other, Some(face))?.is_some(),
                        None => false,
                    };
                    other_on_end.then_some((edge, eu))
                }
                _ => None,
            };
            // If the tangent seam is a foot of a previous rolling ball,
            // both the rail solve and the cap need the very same continuation.
            let continued = match (tangent_seam, &mut *solver) {
                (Some((edge, eu)), SolverObject::ConstantRadius(cr))
                    if eu1::edge(target, eu)? == Some(edge) =>
                {
                    foot::continuation(
                        k,
                        target,
                        cr.as_mut(),
                        face,
                        eu,
                        edge,
                        vertex,
                        self.this_approx_tol_3d(),
                    )?
                }
                _ => None,
            };
            self.continued_foot = None;
            // Not upstream (#38632): on a chamfer's face that the band ends on within that
            // face's own length, only the sides across it are continued. Another corner's
            // continuation of the face is not to be lost for it: one must hold the other.
            let along_chords = if matches!(solver, SolverObject::ConstantRadius(_))
                && mixed
                && total == 3
                && !tangent_end
                && !has_turned_back
                && !self.roll_over
                && seam.is_none()
                && square_end.is_none()
            {
                chord_end::band_ends_along_chords(
                    k,
                    target,
                    solver.base(),
                    need(
                        target.face(face)?.surface.as_ref(),
                        "end face without surface",
                    )?,
                    extension,
                    ext_dist,
                    vertex,
                    self.this_approx_tol_3d(),
                )?
                .filter(|held| {
                    extended_surfaces.get(&face).is_none_or(|other| {
                        let new = held.surface.natural_uv_domain_if_built();
                        let old = other.natural_uv_domain_if_built();
                        new.is_contained_by(&old, EFF_ZERO) || old.is_contained_by(&new, EFF_ZERO)
                    })
                })
            } else {
                None
            };
            let new_surface = if let (Some((edge, eu)), Some(foot)) = (tangent_seam, continued) {
                solver.base_mut().foot_trims.insert(eu, foot.trim);
                self.continued_foot = Some(Box::new((edge, foot.curve)));
                foot.surface
            } else if let Some(held) = along_chords {
                self.end_extension = Some(reach::EndExtension {
                    face,
                    sides: held.sides,
                    how: extension,
                    distance: ext_dist,
                });
                held.surface
            } else {
                let angle = crate::math::rad_to_deg(self.tangency_tol_radians);
                // The other rail can also end inside a circular section
                // with a separate plane at the opposite end.
                let along = match tangent_seam {
                    Some((edge, _))
                        if opposite_end_has_own_plane(k, target, filleted, vertex, angle)? =>
                    {
                        Some(edge)
                    }
                    _ => None,
                };
                let surface = need(
                    target.face(face)?.surface.as_ref(),
                    "end face without surface",
                )?;
                let extension_sides = match along {
                    Some(edge) => tangent_end_extension_sides(k, target, surface, face, edge)?,
                    _ => &BoxSide::ALL,
                };
                self.end_extension = Some(reach::EndExtension {
                    face,
                    sides: extension_sides,
                    how: extension,
                    distance: ext_dist,
                });
                surface
                    .extended_sides(k, extension_sides, extension, ext_dist)?
                    .surface
            };
            // Copy pNewSurface, when possible as an analytic surface
            let new_extend_surface = new_surface.copy_and_add_analytics(k)?;
            // If AddExtendedOriginalSurface() deleted pNewExtendSurface, then
            // pEndFace already had an extended surface, and we don't have to
            // deal with it anymore.
            if Self::add_extended_original_surface_with_map(
                extended_surfaces,
                face,
                new_extend_surface,
            ) {
                new_extend_face = Some(face);
            }
        }

        // Not upstream (#10876): across the cliff's tangent seam the wall is continued as
        // itself, whether or not the end face is, so that it holds the rib's piece and the
        // cap's past its own boundary (S is on its continuation, r2 - h past W). So is a
        // ridge's second end face, past V.
        if let Some((_, wall, _)) = split {
            let surface = need(
                target.face(wall)?.surface.as_ref(),
                "the wall without surface",
            )?;
            let new_surface = surface
                .extended_sides(
                    k,
                    &BoxSide::ALL,
                    crate::surface::extend::Continuity::Natural,
                    ext_dist,
                )?
                .surface
                .copy_and_add_analytics(k)?;
            Self::add_extended_original_surface_with_map(extended_surfaces, wall, new_surface);
        }

        // When adding an endSurface to fill the 'hole',
        // set up the topology for the end cap.
        if mixed {
            // add a filletVertex at the origVertex location
            let fv = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
                point: Point3::ZERO,
                tolerance: 0.0,
                ..Vertex::default()
            })?;
            pseudo.insert_fillet_vertex(fv, FilletVertex::new(k, Some(corner)));
            pseudo
                .fillet_vertex_mut(fv)?
                .set_point_class(PointClassType::Vertex, Some(EntityRef::Vertex(vertex)));
            pseudo
                .fillet_vertex_mut(fv)?
                .set_fillet_vertex_type(FilletVertexType::OnVertex);
            self.vertices.push(fv);

            let v = |i: usize| -> Result<VertexId> {
                need(self.vertices.get(i).copied(), "corner vertex index")
            };
            let (v0, v1, v2) = (v(0)?, v(1)?, v(2)?);

            let rib_index = self.edges.len().saturating_sub(1);
            // Not upstream: a rail rolled onto a face whose foot edge turns back at the rolled-over
            // edge's vertex ends inside that face; the cap's edge from it runs along the foot
            // edge's continuation to that vertex, then along the side edge (`TurnedBack`)
            self.turned_back_arcs = [None, None];
            let cap_splits = if let Some(end) = end_face {
                [
                    if turned_back[0].is_none() {
                        rolled_cap_split(k, target, pseudo, solver.base(), v0, end, vertex)?
                    } else {
                        None
                    },
                    if turned_back[1].is_none() {
                        rolled_cap_split(k, target, pseudo, solver.base(), v1, end, vertex)?
                    } else {
                        None
                    },
                ]
            } else {
                [None, None]
            };
            // the cap's edge on the rail's face along the end face's foot and the next face's
            let run_on_cap = match (run_on, end_face) {
                (Some((rail, run_on)), Some(end_face)) => {
                    let side = need(
                        eu1::edge(target, *need(sides.get(rail), "side index")?)?,
                        "cap side without edge",
                    )?;
                    let (ends, originals, faces) = if rail == 1 {
                        ([v1, v2], [run_on.foot, side], [run_on.seam.wall, end_face])
                    } else {
                        ([v2, v0], [side, run_on.foot], [end_face, run_on.seam.wall])
                    };
                    let (middle, pieces) = run_on::cap_edges_past(
                        k,
                        pseudo,
                        corner,
                        run_on.seam.vertex,
                        ends,
                        originals,
                        faces,
                    )?;
                    self.vertices.push(middle);
                    if total <= 3 {
                        topo_edges.extend(pieces.map(|e| Some(pseudo_edge(e))));
                    }
                    Some((rail, pieces))
                }
                _ => None,
            };
            let edge2 = if let Some((1, pieces)) = run_on_cap {
                self.edges.extend(pieces);
                pieces[1]
            } else if let Some(split) = cap_splits[1] {
                let original = need(eu1::edge(target, sides[1])?, "cap side without edge")?;
                let pieces = split_rolled_cap(k, pseudo, corner, original, [v1, v2], split, true)?;
                self.edges.extend(pieces);
                need(pieces.last().copied(), "split cap without edge")?
            } else if let Some(tb) = turned_back[1] {
                let f = turned_back_vertex(k, pseudo, corner, tb)?;
                self.vertices.push(f);
                // (an end face that stops at W has no edge from there to the rail's end)
                if short1.is_none() {
                    let arc = pseudo.make_fillet_edge(Some(v1), Some(f), Some(corner))?;
                    let fe = pseudo.fillet_edge_mut(arc)?;
                    fe.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
                    fe.set_original_edge(Some(tb.edge));
                    fe.set_original_face(Some(tb.face));
                    self.edges.push(arc);
                    *need(self.turned_back_arcs.get_mut(1), "rail index")? = Some(arc);
                }
                let line = pseudo.make_fillet_edge(Some(f), Some(v2), Some(corner))?;
                pseudo
                    .fillet_edge_mut(line)?
                    .set_fillet_edge_type(FilletEdgeType::OnEdge);
                if total <= 3 {
                    topo_edges.push(Some(pseudo_edge(line)));
                }
                let original = eu1::edge(target, sides[1])?;
                pseudo.fillet_edge_mut(line)?.set_original_edge(original);
                let face1 = eu1::face(target, sides[1])?;
                pseudo.fillet_edge_mut(line)?.set_original_face(face1);
                self.edges.push(line);
                line
            } else {
                // Add 1st fillet edge from expected rail2/sideEdge2 intersection to origVertex
                let edge2 = pseudo.make_fillet_edge(Some(v1), Some(v2), Some(corner))?;
                if pseudo.fillet_vertex(v1)?.fillet_vertex_type()
                    == FilletVertexType::RailXExtendedEdgeuse
                    || tangent_side[1]
                {
                    let fe = pseudo.fillet_edge_mut(edge2)?;
                    fe.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
                    fe.set_original_edge(extend_edge);
                } else {
                    pseudo
                        .fillet_edge_mut(edge2)?
                        .set_fillet_edge_type(FilletEdgeType::OnEdge);
                    if total <= 3 {
                        // Register this edge and process it later
                        // when removing topological vertices
                        topo_edges.push(Some(pseudo_edge(edge2)));
                    }
                    let original = eu1::edge(target, sides[1])?;
                    pseudo.fillet_edge_mut(edge2)?.set_original_edge(original);
                }
                let face1 = eu1::face(target, sides[1])?;
                pseudo.fillet_edge_mut(edge2)?.set_original_face(face1);
                self.edges.push(edge2);
                edge2
            };

            let edge1 = if let Some((0, pieces)) = run_on_cap {
                self.edges.extend(pieces);
                pieces[0]
            } else if let Some(split) = cap_splits[0] {
                let original = need(eu1::edge(target, sides[0])?, "cap side without edge")?;
                let pieces = split_rolled_cap(k, pseudo, corner, original, [v2, v0], split, false)?;
                self.edges.extend(pieces);
                need(pieces.first().copied(), "split cap without edge")?
            } else if let Some(tb) = turned_back[0] {
                let f = turned_back_vertex(k, pseudo, corner, tb)?;
                self.vertices.push(f);
                let line = pseudo.make_fillet_edge(Some(v2), Some(f), Some(corner))?;
                pseudo
                    .fillet_edge_mut(line)?
                    .set_fillet_edge_type(FilletEdgeType::OnEdge);
                if total <= 3 {
                    topo_edges.push(Some(pseudo_edge(line)));
                }
                let original = eu1::edge(target, sides[0])?;
                pseudo.fillet_edge_mut(line)?.set_original_edge(original);
                let face0 = eu1::face(target, sides[0])?;
                pseudo.fillet_edge_mut(line)?.set_original_face(face0);
                self.edges.push(line);
                if short0.is_none() {
                    let arc = pseudo.make_fillet_edge(Some(f), Some(v0), Some(corner))?;
                    let fe = pseudo.fillet_edge_mut(arc)?;
                    fe.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
                    fe.set_original_edge(Some(tb.edge));
                    fe.set_original_face(Some(tb.face));
                    self.edges.push(arc);
                    *need(self.turned_back_arcs.get_mut(0), "rail index")? = Some(arc);
                }
                line
            } else {
                // Add 2nd fillet edge from origVertex to other expected rail1/sideEdge intersection
                let edge1 = pseudo.make_fillet_edge(Some(v2), Some(v0), Some(corner))?;
                if pseudo.fillet_vertex(v0)?.fillet_vertex_type()
                    == FilletVertexType::RailXExtendedEdgeuse
                    || tangent_side[0]
                {
                    let fe = pseudo.fillet_edge_mut(edge1)?;
                    fe.set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
                    fe.set_original_edge(extend_edge);
                } else {
                    pseudo
                        .fillet_edge_mut(edge1)?
                        .set_fillet_edge_type(FilletEdgeType::OnEdge);
                    if total <= 3 {
                        topo_edges.push(Some(pseudo_edge(edge1)));
                    }
                    let original = eu1::edge(target, sides[0])?;
                    pseudo.fillet_edge_mut(edge1)?.set_original_edge(original);
                }
                let face0 = eu1::face(target, sides[0])?;
                pseudo.fillet_edge_mut(edge1)?.set_original_face(face0);
                self.edges.push(edge1);
                edge1
            };
            // The cap's face is oriented at the corner's vertex from the edges before and after
            // it (`MakeFaceBrep` reads the second and third edges): with a turned-back rail 2,
            // the loop starts after the end rib. (Where the end face stops at rail 2's side
            // edge's far vertex, the second edge runs from there to the corner's vertex, as the
            // plain cap's does.)
            if (turned_back[1].is_some() && short1.is_none()) || cap_splits[1].is_some() {
                // the edges from the end rib on, the rib moved to their end
                let rotated: Vec<EdgeId> = self
                    .edges
                    .iter()
                    .take(rib_index)
                    .chain(self.edges.iter().skip(rib_index.saturating_add(1)))
                    .chain(self.edges.get(rib_index))
                    .copied()
                    .collect();
                self.edges = rotated;
            }

            // Not upstream: a chamfer into a plane E past the seam in a plane W runs on into E
            // (`RunsIntoEndFace`): the cap's corner leaves the vertex for E's edge on W, its
            // edges from there run in W and E
            // (`square_end` is only ever a linear chamfer's between planes: see above)
            if let Some(se) = square_end {
                let blended = edge_of(target, filleted)?;
                let into = tangent_leaving_vertex(k, target, blended, vertex)?;
                {
                    let outward = (-into)
                        .unitize()
                        .map_err(|_| run_into(CornerStep::EndFaceRunIntoNoDirection))?;
                    // edge1 runs v2 -> v0 (rail 0's side), edge2 v1 -> v2 (rail 1's)
                    let (on_end_face, on_wall, wall_end) = if square_rail == 0 {
                        (edge1, edge2, v1)
                    } else {
                        (edge2, edge1, v0)
                    };
                    for (e, face) in [(on_end_face, se.end_face), (on_wall, se.wall)] {
                        let fe = pseudo.fillet_edge_mut(e)?;
                        fe.set_fillet_edge_type(FilletEdgeType::Precomputed);
                        fe.set_original_edge(None);
                        fe.set_original_face(Some(face));
                    }
                    let record = pseudo.fillet_vertex_mut(v2)?;
                    record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(se.middle)));
                    record.set_fillet_vertex_type(FilletVertexType::Precomputed);
                    self.runs_into_end_face = Some(RunsIntoEndFace {
                        end_face: se.end_face,
                        middle: se.middle,
                        outward,
                        wall_end,
                        on_edge: v2,
                        on_wall,
                        on_end_face,
                    });
                }
            }

            // the rib's split points, after the vertices the cap is made of
            self.vertices.extend(short_vertices.into_iter().flatten());

            // When endFace connects to more than the filletSurface and 1 other Face,
            // check for gaps
            // Not upstream (#10876): the End across the cliff's tangent seam keeps S, and
            // its cap is split there
            if let Some(se) = seam {
                let fs = need(split_vertex, "the seam's split vertex")?;
                let end_face = need(end_face, "the seam cap's end face")?;
                self.vertices.push(fs);
                let tangent_at_end = tangent_side[1];
                self.seam_cap = Some(crate::blend::fillet_corner::p3::SeamCap {
                    split_vertex: fs,
                    rail_vertex: if tangent_at_end { v0 } else { v1 },
                    end_face,
                    wall: se.wall,
                    seam_point: se.at,
                    seam_vertex: None,
                });
            }
            if let Some(r) = ridge {
                let fs = need(split_vertex, "the ridge's split vertex")?;
                self.vertices.push(fs);
                let [end_face, wall] = r.faces;
                self.seam_cap = Some(crate::blend::fillet_corner::p3::SeamCap {
                    split_vertex: fs,
                    rail_vertex: v1,
                    end_face,
                    wall,
                    seam_point: r.at,
                    seam_vertex: Some(v2),
                });
            }

            if multi_neighbor_end_face {
                return Ok(Some(Nx1GapCheck {
                    edge1,
                    edge2,
                    extended_face: new_extend_face,
                    other_side_edgeuse,
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        constant_trim_coordinates, leaves_off_e, rolled_rail_turns_back, tangent_leaving,
        turns_back, Cylinder, TurnedBack,
    };
    use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
    use crate::boolean::api_brep::boolean_union;
    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
    use crate::kernel::Kernel;
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_curves::create_line_segment;
    use crate::sweep::api_brep::create_linear_sweep;
    use crate::topology::{edge, Brep, EdgeId, VertexId};

    #[test]
    fn recognition_error_falls_back_to_tangent_and_round_builds() {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::error::SolidError;
        use crate::surface::extend::Continuity;

        let recognised = super::optional_cylinder_proof(Err(SolidError::invalid_input(
            "recognition test",
            "injected recognition failure",
        )))
        .unwrap();
        assert!(!recognised);
        let extension = if recognised {
            Continuity::Natural
        } else {
            Continuity::Tangent
        };
        assert_eq!(extension, Continuity::Tangent);
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        // Keep the original supports and their curve associations intact. The
        // executive owns temporary end-face extensions; replacing the body's
        // surfaces here would leave its intersection curves on orphan supports.
        // A plane is not a cylinder, so this box's end walls take exactly the
        // Tangent continuation selected above after the injected proof error.
        for face in body.face_list() {
            let surface = body.face(*face).unwrap().surface.as_ref().unwrap();
            assert!(!super::cylindrical_end_wall(&k, surface).unwrap());
        }
        let edge = body.edge_list()[0];
        fillet_edges(&mut k, &mut body, &[edge], 1.0, 1, 1, 1.0).unwrap();
        crate::topology::integrity::check(&body).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&body).unwrap());
        for error in [
            SolidError::cancelled("recognition test"),
            SolidError::OutOfFuel {
                operation: "recognition test",
                spent: 1,
                limit: 1,
            },
        ] {
            assert!(super::optional_cylinder_proof(Err(error))
                .unwrap_err()
                .is_cancelled());
        }
    }

    #[test]
    fn a_sloped_trim_does_not_become_constant_when_its_endpoints_round() {
        let origin = Point3::new(0.0, 1.0, 0.0);
        let horizontal = Line::infinite(origin, Vec3::X, 2, false);
        let sloped = Line::infinite(origin, Vec3::new(1.0, -f64::EPSILON / 8.0, 0.0), 2, false);
        assert_eq!(sloped.evaluate_point(0.0).y, sloped.evaluate_point(1.0).y);
        assert_eq!(
            constant_trim_coordinates(&Curve::from(sloped)).unwrap(),
            (None, None)
        );
        assert_eq!(
            constant_trim_coordinates(&Curve::from(horizontal)).unwrap(),
            (None, Some(1.0))
        );
    }

    /// The prism `height` tall along z on the closed polygon `pts` (in z = 0).
    fn prism(k: &mut Kernel, pts: &[(f64, f64)], height: f64) -> Brep {
        let p = |i: usize| {
            let (x, y) = pts[i % pts.len()];
            Point3::new(x, y, 0.0)
        };
        let sides: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::from(create_line_segment(p(i), p(i + 1)).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), height, true).unwrap()
    }

    /// The one vertex of `b` at `at`.
    fn vertex_at(b: &Brep, at: Point3) -> VertexId {
        let found: Vec<VertexId> = b
            .vertex_list()
            .iter()
            .copied()
            .filter(|&v| b.vertex(v).unwrap().point.distance(at) < 1e-9)
            .collect();
        assert_eq!(found.len(), 1, "vertices at {at:?}: {found:?}");
        found[0]
    }

    /// The one edge of `b` between the vertices `p` and `q`.
    fn edge_between(b: &Brep, p: VertexId, q: VertexId) -> EdgeId {
        let found: Vec<EdgeId> = b
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let ends = (
                    edge::start_vertex(b, e).unwrap(),
                    edge::end_vertex(b, e).unwrap(),
                );
                ends == (Some(p), Some(q)) || ends == (Some(q), Some(p))
            })
            .collect();
        assert_eq!(found.len(), 1, "edges between {p:?} and {q:?}: {found:?}");
        found[0]
    }

    /// An arm 5 thick (`[-20, 0] x [-25, 5]` in plan) joined to a boss 20 tall whose wall X is
    /// the vertical plane through the line x = y = 0, at `crease_deg` to the arm's side wall S
    /// (x = 0) and turned convexly from it: in plan the boss is the strip `s w + t l`
    /// (s in [-15, 15], t in [0, 10]), `w = (sin c, cos c)`, `l` a quarter turn left of `w`.
    /// At V = (0, 0, 5) meet E (S and the arm's top P, arriving from (0, -25, 5) along +y), T
    /// (S and X, the vertical edge below V, a crease of c) and N (X and P, the boss's foot on
    /// the arm, leaving V along -w): N's tangent lies c from antiparallel to E's. #16027's
    /// taller boss, its foot tangent to S, with the tangency opened to a crease of c.
    fn arm_and_creased_boss(k: &mut Kernel, crease_deg: f64) -> Brep {
        let arm = prism(
            k,
            &[(-20.0, -25.0), (0.0, -25.0), (0.0, 5.0), (-20.0, 5.0)],
            5.0,
        );
        let c = crease_deg.to_radians();
        let (w, l) = ((det::sin(c), det::cos(c)), (-det::cos(c), det::sin(c)));
        let at = |s: f64, t: f64| (s * w.0 + t * l.0, s * w.1 + t * l.1);
        let boss = prism(
            k,
            &[
                at(-15.0, 0.0),
                at(15.0, 0.0),
                at(15.0, 10.0),
                at(-15.0, 10.0),
            ],
            20.0,
        );
        boolean_union(k, arm, boss).unwrap()
    }

    /// #16354's 45 degree turn-back band, old to new, on a body: a round rolled from S over T
    /// onto X, its corner at (0, -25, 5) and its side edge E ([`arm_and_creased_boss`]). T
    /// counts as smooth (the tolerance, 1.45 rad, lies above every crease here; E and N do
    /// not), so whether the rolled rail turns back at V is decided by N's tangent against E's.
    /// At a crease of 30 degrees it does: `TurnedBack` at V, along N, on X. At 60 and 80
    /// degrees N lies past 45 degrees from antiparallel but still at a negative dot product
    /// (before #16354 both were turned back, the same `TurnedBack`); it does not, and the
    /// vertex keeps the type it had before #16027.
    #[test]
    fn a_rolled_rail_turns_back_only_within_45_degrees_of_antiparallel() {
        let tol = 1.45;
        for (crease_deg, turned) in [(30.0, true), (60.0, false), (80.0, false)] {
            let mut k = Kernel::default();
            let mut b = arm_and_creased_boss(&mut k, crease_deg);
            let c = f64::to_radians(crease_deg);
            let corner = vertex_at(&b, Point3::new(0.0, -25.0, 5.0));
            let far = vertex_at(&b, Point3::new(0.0, 0.0, 5.0));
            let foot = vertex_at(
                &b,
                Point3::new(-15.0 * det::sin(c), -15.0 * det::cos(c), 5.0),
            );
            let below = vertex_at(&b, Point3::new(0.0, 0.0, 0.0));
            let e = edge_between(&b, corner, far);
            let n = edge_between(&b, far, foot);
            let t = edge_between(&b, far, below);
            // V holds just E, N and T; T is smooth within the tolerance, E and N are not
            let mut at_far = crate::topology::vertex::edges(&b, far, None).unwrap();
            at_far.sort();
            let mut want = vec![e, n, t];
            want.sort();
            assert_eq!(at_far, want, "crease {crease_deg}");
            for (x, smooth) in [(t, true), (e, false), (n, false)] {
                assert_eq!(
                    test_manifold_tangent_rollover(&k, &mut b, x, tol)
                        .unwrap()
                        .0,
                    smooth,
                    "crease {crease_deg}: {x:?}"
                );
            }
            // S: T's face that E shares; X: T's other face, which N lies on too
            let e_faces = edge::faces(&b, e, None).unwrap();
            let t_faces = edge::faces(&b, t, None).unwrap();
            let s = *t_faces.iter().find(|f| e_faces.contains(f)).unwrap();
            let x = *t_faces.iter().find(|&&f| f != s).unwrap();
            assert!(edge::faces(&b, n, None).unwrap().contains(&x));
            // N's tangent leaving V lies the crease from antiparallel to E's arriving there,
            // at a negative dot product (the test before #16354)
            let te = if edge::end_vertex(&b, e).unwrap() == Some(far) {
                crate::topology::vertex::edge_end_tangent(&k, &b, e, false).unwrap()
            } else {
                -crate::topology::vertex::edge_end_tangent(&k, &b, e, true).unwrap()
            };
            let tn = tangent_leaving(&k, &b, n, far).unwrap().unwrap();
            let off = det::acos(-te.dot(tn) / (te.length() * tn.length()));
            assert!((off - c).abs() < 1e-9, "crease {crease_deg}: {off}");
            assert!(te.dot(tn) < 0.0, "crease {crease_deg}");
            let side = edge::edgeuses(&b, e, None, None).unwrap()[0];
            let got = rolled_rail_turns_back(&k, &mut b, side, corner, x, tol).unwrap();
            let expected = turned.then_some(TurnedBack {
                far,
                edge: n,
                face: x,
            });
            assert_eq!(got, expected, "crease {crease_deg}");
        }
    }

    /// The turn-back test takes N's tangent within 45 degrees of E's reversed, and nothing
    /// short of it: a tangent merely past square to E (a negative dot product, the old test) is
    /// not turned back. Zero vectors and NaN are not either.
    #[test]
    fn turning_back_needs_to_be_nearer_antiparallel_than_square() {
        let te = Vec3::new(2.0, 0.0, 0.0);
        let at = |deg: f64| {
            let t = deg.to_radians();
            Vec3::new(-3.0 * det::cos(t), 3.0 * det::sin(t), 0.0)
        };
        // straight back, and either side of 45 degrees
        assert!(turns_back(te, at(0.0)));
        assert!(turns_back(te, at(44.9)));
        assert!(!turns_back(te, at(45.1)));
        // a tangent only past square (dot < 0): the old test took it
        assert!(te.dot(at(80.0)) < 0.0);
        assert!(!turns_back(te, at(80.0)));
        // along E, square to it, zero and NaN
        assert!(!turns_back(te, -at(0.0)));
        assert!(!turns_back(te, at(90.0)));
        assert!(!turns_back(te, Vec3::new(0.0, 0.0, 0.0)));
        assert!(!turns_back(Vec3::new(0.0, 0.0, 0.0), at(0.0)));
        let nan = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
        assert!(!turns_back(te, nan));
        assert!(!turns_back(nan, at(0.0)));
    }

    /// Leaving off E is the counterpart: N's tangent more than 45 degrees from E's own, turned
    /// back, square or between, and nothing within 45 degrees of running on along E. Every
    /// turned-back tangent leaves off E. Zero vectors and NaN do not.
    #[test]
    fn leaving_off_e_needs_to_be_farther_than_45_degrees_from_running_on() {
        let te = Vec3::new(2.0, 0.0, 0.0);
        let at = |deg: f64| {
            let t = deg.to_radians();
            Vec3::new(3.0 * det::cos(t), 3.0 * det::sin(t), 0.0)
        };
        // along E, and either side of 45 degrees from it
        assert!(!leaves_off_e(te, at(0.0)));
        assert!(!leaves_off_e(te, at(44.9)));
        assert!(leaves_off_e(te, at(45.1)));
        // square, past square, straight back
        assert!(leaves_off_e(te, at(90.0)));
        assert!(leaves_off_e(te, at(120.0)));
        assert!(leaves_off_e(te, at(180.0)));
        for deg in [135.1, 150.0, 180.0] {
            assert!(turns_back(te, at(deg)) && leaves_off_e(te, at(deg)));
        }
        assert!(!leaves_off_e(te, Vec3::new(0.0, 0.0, 0.0)));
        assert!(!leaves_off_e(Vec3::new(0.0, 0.0, 0.0), at(90.0)));
        let nan = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
        assert!(!leaves_off_e(te, nan));
        assert!(!leaves_off_e(nan, at(90.0)));
    }

    /// A cylinder holds a segment only when every point of it lies within the tolerance: a
    /// ruling on it or off it inside the tolerance, and a short chord whose middle stays
    /// inside it, do. A chord with its ends and midpoint within the tolerance but farther off
    /// between them does not (the unit cylinder along z: W on it, R and the midpoint 0.01 off,
    /// more than 0.0104 off at five-twelfths), nor a ruling just past the tolerance, nor NaN.
    /// A fitted edge tangent to the segment's line at W. The control points of the span at W are
    /// `(0, 0)`, `(0.473, -8.7e-5)`, `(1.231, 0.039)`, `(2.328, 0.25)` along and across: the second
    /// lies 8.7e-5 past the line, and the curve itself, `h = -2.61e-4 t + 0.1175 t^2 + ...`, at most
    /// `(2.61e-4)^2 / (4 * 0.1175) = 1.45e-7`. So it keeps to the side it rises on within 1e-5 and
    /// not within 1e-8, and never to the other. A net 1e-6 off the line keeps to both.
    #[test]
    fn a_fitted_edge_tangent_at_w_keeps_to_the_side_its_curve_is_on() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let edge = |h: [f64; 4]| {
            let points = [0.0, 0.473, 1.231, 2.328]
                .iter()
                .zip(h)
                .map(|(&a, h)| CPoint::new(a, h, 0.0, 1.0))
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            NurbCurve::new(points, 3, knots).expect("curve")
        };
        let keeps = |curve: &NurbCurve, tol: f64, side: f64| {
            let frame = super::SegmentFrame {
                w: Point3::new(0.0, 0.0, 0.0),
                along: Vec3::new(1.0, 0.0, 0.0),
                across: Vec3::new(0.0, 1.0, 0.0),
                length: 0.01,
                tol,
            };
            super::keeps_to_side(curve, 0.0, 1.0, &frame, side).expect("proof")
        };
        let rising = edge([0.0, -8.7e-5, 0.039, 0.25]);
        assert!(keeps(&rising, 1e-5, 1.0));
        assert!(!keeps(&rising, 1e-8, 1.0));
        assert!(!keeps(&rising, 1e-5, -1.0));
        let along = edge([0.0, 1e-6, -1e-6, 0.0]);
        assert!(keeps(&along, 1e-5, 1.0) && keeps(&along, 1e-5, -1.0));
    }

    #[test]
    fn a_cylinder_holds_a_segment_only_within_the_tolerance_all_along_it() {
        let cylinder = Cylinder {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 1.0,
        };
        let tol = 0.010_001;
        let at = |radius: f64, deg: f64, z: f64| {
            let t = deg.to_radians();
            Point3::new(radius * det::cos(t), radius * det::sin(t), z)
        };
        // rulings, on it and either side of it inside the tolerance, and just past it
        let w = at(1.0, 0.0, 0.0);
        assert!(cylinder.holds_segment(w, at(1.0, 0.0, 5.0), tol));
        assert!(cylinder.holds_segment(at(1.009, 30.0, -2.0), at(1.009, 30.0, 3.0), tol));
        assert!(cylinder.holds_segment(at(0.991, 30.0, 3.0), at(0.991, 30.0, -2.0), tol));
        assert!(!cylinder.holds_segment(at(1.0101, 30.0, -2.0), at(1.0101, 30.0, 3.0), tol));
        assert!(!cylinder.holds_segment(at(0.9899, 30.0, -2.0), at(0.9899, 30.0, 3.0), tol));
        // a chord whose ends lie 0.005 out and its middle 0.004 in
        let half = det::acos(0.996_f64 / 1.005).to_degrees();
        assert!(cylinder.holds_segment(at(1.005, -half, 0.0), at(1.005, half, 1.0), tol));
        // the chord on it at W, its ends and midpoint within the tolerance, not between them
        let r = Point3::new(0.950_15, 0.117_314_977_5_f64.sqrt(), 0.0);
        let off = |p: Point3| (det::hypot(p.x, p.y) - 1.0).abs();
        assert!(off(r) <= tol && off(w + (r - w) * 0.5) <= tol);
        assert!(off(w + (r - w) * (5.0 / 12.0)) > 0.0104);
        assert!(!cylinder.holds_segment(w, r, tol));
        assert!(!cylinder.holds_segment(r, w, tol));
        // NaN
        assert!(!cylinder.holds_segment(w, Point3::new(f64::NAN, 0.0, 0.0), tol));
        assert!(!cylinder.holds_segment(Point3::new(f64::NAN, 0.0, 0.0), w, tol));
    }

    /// E and N at a T tangent only within the tolerance: P = z = 0 meets S (normal at `phi`
    /// from P's) along E, and X along N, turned back. X's normal is `delta` off S's in the
    /// direction at `theta` from the one square to the nP, nS plane, towards the one in that
    /// plane (which tilts it towards or away from nP).
    fn tolerance_tangent(phi: f64, delta: f64, theta: f64) -> (Vec3, Vec3) {
        let n_p = Vec3::new(0.0, 0.0, 1.0);
        let n_s = Vec3::new(det::sin(phi), 0.0, det::cos(phi));
        let square = Vec3::new(0.0, 1.0, 0.0);
        let in_plane = Vec3::new(det::cos(phi), 0.0, -det::sin(phi));
        let off = square * det::cos(theta) + in_plane * det::sin(theta);
        let n_x = n_s * det::cos(delta) + off * det::sin(delta);
        (n_p.cross(n_s), -n_p.cross(n_x))
    }

    /// `sin phi / (tan delta sqrt(1 + cos² phi))`: at least 1 where every offset direction
    /// keeps N within 45 degrees of antiparallel (the worst case's closed form).
    fn margin(phi: f64, delta: f64) -> f64 {
        det::sin(phi) / (det::tan(delta) * (1.0 + det::cos(phi) * det::cos(phi)).sqrt())
    }

    /// The offset directions swept: 720 about S's normal.
    fn thetas() -> impl Iterator<Item = f64> {
        (0..720).map(|i| f64::from(i) * std::f64::consts::TAU / 720.0)
    }

    /// The review's case: tangency tolerance 0.03, X's normal 0.02 off S's at the vertex, P
    /// meeting S at 20 degrees. N lies 0.058 off antiparallel, past the tolerance (so a test
    /// at the tolerance would fall back to the vertex type #16027 replaced), and is turned
    /// back. So is every tolerance-tangent T on the safe side of the bound
    /// `sin phi >= tan delta sqrt(1 + cos² phi)`, in every swept offset direction, and an
    /// exactly tangent one at any phi; the same geometry continuing (N reversed) is not.
    /// Just inside the bound some direction is not turned back: the old vertex type.
    #[test]
    fn a_t_tangent_only_within_tolerance_still_turns_back() {
        let (te, tn) = tolerance_tangent(20.0_f64.to_radians(), 0.02, 0.0);
        let off = det::acos(-te.dot(tn) / (te.length() * tn.length()));
        assert!(off > 0.03 && (off - 0.0585).abs() < 1e-3, "{off}");
        assert!(turns_back(te, tn));
        assert!(!turns_back(te, -tn));
        for delta in [0.0, 1e-6, 0.01, 0.03, 0.1] {
            for phi_deg in [1.0, 2.5, 5.0, 9.0, 20.0, 45.0, 90.0, 135.0, 175.0] {
                let phi = f64::to_radians(phi_deg);
                if margin(phi, delta) < 1.001 {
                    continue;
                }
                for theta in thetas() {
                    let (te, tn) = tolerance_tangent(phi, delta, theta);
                    assert!(
                        turns_back(te, tn),
                        "delta {delta}, phi {phi_deg}, theta {theta}"
                    );
                    assert!(
                        !turns_back(te, -tn),
                        "delta {delta}, phi {phi_deg}, theta {theta}"
                    );
                }
            }
        }
        // at the bound and just inside it (phi 2.43 degrees at delta 0.03)
        for delta in [0.03_f64, 0.1] {
            let bound = |m: f64| {
                // sin phi = m tan delta sqrt(1 + cos² phi), solved for sin² phi
                let t2 = det::powi(m * det::tan(delta), 2);
                det::asin((t2 * 2.0 / (1.0 + t2)).sqrt())
            };
            let outside = bound(1.001);
            assert!((margin(outside, delta) - 1.001).abs() < 1e-9);
            assert!(thetas().all(|theta| {
                let (te, tn) = tolerance_tangent(outside, delta, theta);
                turns_back(te, tn)
            }));
            let inside = bound(0.99);
            assert!(thetas().any(|theta| {
                let (te, tn) = tolerance_tangent(inside, delta, theta);
                !turns_back(te, tn)
            }));
        }
    }
}
