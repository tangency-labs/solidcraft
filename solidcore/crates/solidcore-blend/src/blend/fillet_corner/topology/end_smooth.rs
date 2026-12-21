//! Topology of the blend corner's End at a smooth vertex: the blend cut by a plane through
//! the vertex, where its first rail reaches its face's end ([`end_cap`]).
//!
//! Upstream: none. The fork's `source/SMLib/src/SmBlendCornerEnd.cpp`
//! (tangency-labs/smlib `41a39ec`, smlib#124).
//!
//! | Rust                                         | Fork                                   |
//! |----------------------------------------------|----------------------------------------|
//! | [`FilletCorner::make_end_at_smooth_vertex`]  | `SmBlendCorner::MakeEndAtSmoothVertex` |
//!
//! Deviations: the caller resolves `GetFilletSolverOfEdgeuse` of the blended edge use
//! ([`EndAtSmoothTopologyEnv::solver_eu_solver`]). A missing solver, face or curve the
//! fork dereferences through `NER` is `SM_ERR_NULL_POINTER`; other missing topology is
//! an input error. The cap's plane is kept on the corner ([`FilletCorner::end_cap`],
//! `m_pEndCap`). Not the fork's: the cap is square to the edge only where no face beside the round ends at
//! the vertex across the square plane; where one does, it holds that face's end ([`end_cap`]).
//! No recursion (WR-697).

use super::{defect, missing_defect, need, new_corner_vertex, radial, NO_SOLVER_OF_BLENDED_EU};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletSolverId,
    FilletVertex, FilletVertexType,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::curve::curve::p2::BSPLINE_CURVE_TYPE;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec2, Vec3};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::api_queries::edge_closest_point;
use crate::surface::plane::Plane;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2::binormal_ignoring_status;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::fillet_corner::topology::end_smooth";

/// Actual objects `SmBlendCorner::MakeEndAtSmoothVertex` uses.
#[derive(Debug)]
pub struct EndAtSmoothTopologyEnv<'a> {
    /// The executive's kernel.
    pub k: &'a Kernel,
    /// The target whose edge uses the corner stores.
    pub target: &'a mut Brep,
    /// The executive's actual pseudo-B-rep.
    pub pseudo: &'a mut FilletBrep,
    /// This corner's identity in the executive's corner store.
    pub corner: FilletCornerId,
    /// The executive's solver store.
    pub solvers: &'a [Option<SolverObject>],
    /// `GetFilletSolverOfEdgeuse` of `(*m_pSolverEUs)[0]` (`None`: `NULL`).
    pub solver_eu_solver: Option<FilletSolverId>,
}

/// The geometry of the round at its End: the blended edge, the round's faces, its radius, the
/// angle at which a face's end is a crease and the corner's tangency tolerance.
#[derive(Debug, Clone, Copy)]
struct EndAt {
    vertex: VertexId,
    fil_eu: EdgeuseId,
    blended: EdgeId,
    faces: [FaceId; 2],
    /// The blended edge's unit tangent at the vertex, as its curve runs.
    tangent: Vec3,
    /// The unit direction from the vertex along the blended edge, onto the round.
    onto: Vec3,
    radius: f64,
    crease_rad: f64,
    /// The corner's 3D tolerance.
    tol_3d: f64,
    /// The cosine of the corner's tangency tolerance: an edge leaving the vertex within it of
    /// the blended edge's line is tangent to it there.
    tangent_cos: f64,
}

/// Not the fork's (tangency-labs/solidcraft#15437): the End's cap at a smooth vertex, the plane
/// through the vertex where the round ends. The round ends where its first rail reaches the end
/// of the face it rolls on (the minimal trim: the blend trimmed at the first boundary of a face
/// it touches); the fork's cap is square to the edge, which is that rule where no face ends
/// across it. A face of the round ends at the vertex in an edge other than the blended edge; that
/// end bounds the cap only when it leaves the vertex across the blended edge's line (an edge
/// within the corner's tangency tolerance of that line is one the round runs on into, or the end
/// of a face that closes to a cusp there, which no rail reaches), when it is a crease (its faces meeting at more than `crease_rad`: a tangent end is rolled over, as
/// in tangency-labs/solidcore#2406) and leans over the round (it makes an acute angle with the
/// blended edge), so the square plane would cross it and end the rail on the face beyond, which
/// the round does not touch. The cap then holds the face's end: the plane through the vertex
/// and the point where the rail meets that end (the end met at the rail's distance from the
/// blended edge, `radius tan(turn / 2)` for the faces' turn at the vertex), the one closest to
/// square to the edge; two such ends, the plane through both. The cap's trace on each face then
/// runs from the vertex into that face: on a face that ends there, along its end; on one that runs
/// on past the vertex, between the blended edge and the edge the round runs on into, nearly in
/// line with it (so a rail that ends a little past the vertex still ends on its face).
///
/// # Errors
/// Those of the edge and face queries, the evaluations and the unitizations.
fn end_cap(k: &Kernel, target: &mut Brep, at: &EndAt) -> Result<Vec3> {
    let origin = vertex::point(target, at.vertex)?;
    let ivl = edge::interval(target, at.blended)?;
    let t = if edge::start_vertex(target, at.blended)? == Some(at.vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    // the faces' normals at the vertex, and their turn across the edge
    let n0 = binormal_ignoring_status(k, target, at.fil_eu, t, false)?
        .face_normal
        .unitize()?;
    let n1 = binormal_ignoring_status(k, target, radial(target, at.fil_eu)?, t, false)?
        .face_normal
        .unitize()?;
    let turn = n0.angle_between(n1)?;
    // the rails' distance from the blended edge at the vertex
    let reach = at.radius * det::tan(turn / 2.0);

    let mut held: Vec<Vec3> = Vec::new();
    for face in at.faces {
        for e in vertex::edges(target, at.vertex, Some(face))? {
            if e == at.blended || !is_crease_at(k, target, at.vertex, e, at.crease_rad)? {
                continue;
            }
            let Some(curve) = edge::curve(target, e)? else {
                continue;
            };
            let ivl = edge::interval(target, e)?;
            let from_start = edge::start_vertex(target, e)? == Some(at.vertex);
            let pv = curve.evaluate(
                k,
                if from_start { ivl.min() } else { ivl.max() },
                1,
                true,
                true,
            )?;
            let Some(&d) = pv.get(1) else { continue };
            let d = if from_start { d } else { -d }.unitize()?;
            let lean = d.dot(at.onto);
            if lean.abs() >= at.tangent_cos {
                // tangent to the blended edge's line: the edge the round runs on into, or a
                // face's end closing to a cusp, which no rail reaches
                continue;
            }
            if lean <= 0.0 || reach * lean <= at.tol_3d * (1.0 - lean * lean).sqrt() {
                // the square plane's trace stays on the face: this end does not bound the cap.
                // Not the fork's (tangency-labs/solidcraft#17715): nor does an end that leans
                // over the round so little that the plane holding it meets the end at the
                // rail's distance within the corner's 3D tolerance of the square plane
                // (`reach lean / sqrt(1 - lean^2)`, the rail `reach` from the edge): a ring's
                // rim circle where the blended edge, its meridian arc, ends, square to it and
                // leaning only by its tangent's rounding
                continue;
            }
            // where the rail meets the face's end: the end at the rail's distance from the edge
            let along = reach / (1.0 - lean * lean).sqrt();
            let met = edge_closest_point(k, target, e, origin + d * along)?;
            let dir = (met.closest.point - origin).unitize().unwrap_or(d);
            if !held.iter().any(|h| h.cross(dir).length() <= 1e-12) {
                held.push(dir);
            }
        }
    }
    let through = match held.as_slice() {
        [] => return Ok(at.tangent),
        [d] => at.tangent - *d * at.tangent.dot(*d),
        [d0, d1, ..] => {
            let both = d0.cross(*d1);
            if both.length() <= 1e-12 {
                at.tangent - *d0 * at.tangent.dot(*d0)
            } else {
                both
            }
        }
    };
    let mut n = through.unitize()?;
    if n.dot(at.tangent) < 0.0 {
        n = -n;
    }
    Ok(n)
}

/// Whether edge `e`'s two faces meet at `vertex` at an angle over `angle_rad`: each edge use's
/// binormal there is off square to the other face's normal by more than it. A lamina or
/// non-manifold edge is no crease.
///
/// # Errors
/// Those of the edge queries and the binormal evaluations.
fn crease_exceeds_angle(n0: Vec3, n1: Vec3, b0: Vec3, b1: Vec3, angle_rad: f64) -> bool {
    if n0.dot(n1) < 0.0 {
        return true;
    }
    let off = b1.dot(n0).abs().max(b0.dot(n1).abs());
    if !off.is_finite() {
        return false;
    }
    det::asin(off.min(1.0)) > angle_rad
}

fn is_crease_at(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    e: EdgeId,
    angle_rad: f64,
) -> Result<bool> {
    if !edge::is_manifold(target, e)? {
        return Ok(false);
    }
    let ivl = edge::interval(target, e)?;
    let at = if edge::start_vertex(target, e)? == Some(vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    let Some(eu0) = edge::primary_edgeuse(target, e)? else {
        return Ok(false);
    };
    let Some(eu_other) = eu1::radial(target, eu0)? else {
        return Ok(false);
    };
    let r0 = binormal_ignoring_status(k, target, eu0, at, false)?;
    let r1 = binormal_ignoring_status(k, target, eu_other, at, false)?;
    let (Ok(n0), Ok(n1), Ok(b0), Ok(b1)) = (
        r0.face_normal.unitize(),
        r1.face_normal.unitize(),
        r0.binormal.unitize(),
        r1.binormal.unitize(),
    ) else {
        return Ok(false);
    };
    Ok(crease_exceeds_angle(n0, n1, b0, b1, angle_rad))
}

/// Why a blended edge use at a smooth vertex without a face is the kernel's fault.
const NO_BLEND_FACE: &str = "the blended edge use or its radial has no face, though the blend's \
     solver was set up on the faces of both";

impl FilletCorner {
    /// The fork's `SmBlendCorner::MakeEndAtSmoothVertex` (41a39ec): the End at a smooth
    /// vertex (`SM_BEND_AT_SMOOTH`). The blend is cut by the plane P through the vertex
    /// where its first rail reaches its face's end ([`end_cap`]: square to its edge where no
    /// face ends across that plane; [`FilletCorner::end_cap`], sized from the side faces'
    /// tight boxes). Each rail ends where it crosses P (`SM_FV_RAIL_X_EXTENDED_EDGEUSE`,
    /// found by `CalcRailIntEndSurface` on the cap); the end rib is the blend's
    /// intersection with P between the rails' ends (`SM_FE_FILLET_X_SIDE_FACE`); the
    /// cap's other two edges are the side faces' traces in P from the rails' ends to the
    /// vertex (`SM_FE_PRECOMPUTED`, `SM_FV_ON_VERTEX`; their curves `CalcEndCapEdges`).
    /// The corner is not blending.
    ///
    /// Allocations and corner-list insertions occur in the fork's order and remain
    /// visible if a later operation fails.
    ///
    /// # Errors
    /// A reviewed defect (`SM_ERR_NULL_POINTER`) without solver, side faces or edge curve;
    /// those of the evaluation, the unitizations, the tight boxes, the plane's NURB, the
    /// cap's queries and the pseudo-topology operations.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub fn make_end_at_smooth_vertex(&mut self, env: EndAtSmoothTopologyEnv<'_>) -> Result<()> {
        let EndAtSmoothTopologyEnv {
            k,
            target,
            pseudo,
            corner,
            solvers,
            solver_eu_solver,
        } = env;
        let nul = |why: &'static str| missing_defect(OP, why);
        let fil_eu = need(
            self.solver_eus
                .as_deref()
                .and_then(|eus| eus.first())
                .copied(),
            "corner without blended edge use",
        )?;
        let solver = solver_eu_solver
            .and_then(|id| solvers.get(id.0 as usize))
            .and_then(Option::as_ref)
            .map(SolverObject::base)
            .ok_or_else(|| nul(NO_SOLVER_OF_BLENDED_EU))?;
        let geom = solver.first_fillet_geom()?;
        let faces = [
            eu1::face(target, fil_eu)?.ok_or_else(|| nul(NO_BLEND_FACE))?,
            eu1::face(target, radial(target, fil_eu)?)?.ok_or_else(|| nul(NO_BLEND_FACE))?,
        ];
        let corner_vertex = need(self.vertex, "corner without vertex")?;

        // P: through the vertex, where the first rail reaches its face's end
        self.end_cap = Some(end_cap_surface(
            k,
            target,
            self,
            solver,
            fil_eu,
            corner_vertex,
            faces,
        )?);

        // the rails' ends on P, and the vertex
        let mut ends = [None, None];
        for (ii, &face) in faces.iter().enumerate() {
            let fv = new_corner_vertex(k, pseudo, corner)?;
            let v = pseudo.fillet_vertex_mut(fv)?;
            v.set_point_class(PointClassType::Face, Some(EntityRef::Face(face)));
            v.set_fillet_vertex_type(FilletVertexType::RailXExtendedEdgeuse);
            self.vertices.push(fv);
            // 0 or 1: the rail whose first edge use is on the face, else the other
            let rail = solver.find_index_of_rail_on_face(target, Some(face))?;
            pseudo.make_rail_edgeuse_on(
                geom,
                rail,
                Some(fv),
                OrientType::Unknown,
                None,
                CornerLookup {
                    this: Some((Some(corner), self)),
                    ..Default::default()
                },
                solver,
                target,
            )?;
            if let Some(slot) = ends.get_mut(ii) {
                *slot = Some(fv);
            }
        }
        let [Some(end0), Some(end1)] = ends else {
            return Err(defect(
                OP,
                "the rails' ends on the end cap were not made, though the loop above makes one \
                 for each of the blend's two faces",
            ));
        };
        // the end rib, then the cap's edges on the side faces: a loop of the cap
        let rib = pseudo.make_fillet_edge(Some(end0), Some(end1), Some(corner))?;
        pseudo
            .fillet_edge_mut(rib)?
            .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        let prim = need(
            eu1::primary_edgeuse(pseudo.brep(), rib)?,
            "fillet edge without primary edge use",
        )?;
        pseudo.set_edgeuse_fillet_geom(prim, Some(geom))?;
        self.edges.push(rib);
        let _on_vertex =
            self.push_end_cap_loop(k, pseudo, corner, corner_vertex, [end0, end1], faces)?;

        self.blending = false;
        Ok(())
    }

    /// The cap's loop beside its end rib (already the corner's first edge, between the rails'
    /// ends `ends`, `ends[i]` on `faces[i]`): the fillet vertex on the corner's vertex
    /// (`SM_FV_ON_VERTEX`) and the cap's two edges on the side faces from the rails' ends to
    /// it (`SM_FE_PRECOMPUTED`; their curves `CalcEndCapEdges`), in the order
    /// `MakeEndAtSmoothVertex` makes them (the loop's orientation is read from them). Returns
    /// the vertex on the corner's vertex, its geometry still to be placed (`CalcVertOnVert`).
    ///
    /// # Errors
    /// Those of the pseudo-topology operations.
    pub(crate) fn push_end_cap_loop(
        &mut self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        corner: FilletCornerId,
        corner_vertex: VertexId,
        ends: [VertexId; 2],
        faces: [FaceId; 2],
    ) -> Result<VertexId> {
        let [end0, end1] = ends;
        let on_vertex = new_corner_vertex(k, pseudo, corner)?;
        let v = pseudo.fillet_vertex_mut(on_vertex)?;
        v.set_point_class(
            PointClassType::Vertex,
            Some(EntityRef::Vertex(corner_vertex)),
        );
        v.set_fillet_vertex_type(FilletVertexType::OnVertex);
        self.vertices.push(on_vertex);

        let [face0, face1] = faces;
        let on_second = pseudo.make_fillet_edge(Some(end1), Some(on_vertex), Some(corner))?;
        let fe = pseudo.fillet_edge_mut(on_second)?;
        fe.set_fillet_edge_type(FilletEdgeType::Precomputed);
        fe.set_original_face(Some(face1));
        self.edges.push(on_second);
        let on_first = pseudo.make_fillet_edge(Some(on_vertex), Some(end0), Some(corner))?;
        let fe = pseudo.fillet_edge_mut(on_first)?;
        fe.set_fillet_edge_type(FilletEdgeType::Precomputed);
        fe.set_original_face(Some(face0));
        self.edges.push(on_first);
        Ok(on_vertex)
    }

    /// When this corner's smooth-end cap plane is coplanar with a planar step face `P`
    /// meeting one of the round's side faces along its cap edge `e_side`, and the end rib
    /// crosses another edge `e_wall` of `P` at an interior point `p_cross`, split `rib` at
    /// `p_cross`:
    /// - `rib_cap` (outside `P`, `orig_face = None`) stays in `self.edges` so the cap face
    ///   does not overlap `P` with opposite normal;
    /// - `rib_step` (on `P`, `orig_face = Some(step_face)`) is kept in `geom.side_eus` so
    ///   insertion splits `P` along `rib_step` and trimming removes `P`'s corner wedge;
    /// - the side cap edge along `e_side` is replaced in `self.edges` by `on_step` along
    ///   `e_wall` (`v_cross <-> on_vertex`, `FilletEdgeType::OnEdge`, `original_face = Some(wall_face)`).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn split_smooth_end_at_step_face(
        &mut self,
        k: &mut Kernel,
        target: &mut Brep,
        pseudo: &mut FilletBrep,
        corner: FilletCornerId,
    ) -> Result<()> {
        let Some(cap) = self.end_cap.clone() else {
            return Ok(());
        };
        let Some(corner_vertex) = self.vertex else {
            return Ok(());
        };
        let [rib, e_second, e_first] = self.edges.as_slice() else {
            return Ok(());
        };
        let (rib, e_second, e_first) = (*rib, *e_second, *e_first);
        if pseudo.fillet_edge(rib)?.fillet_edge_type() != FilletEdgeType::FilletXSideFace {
            return Ok(());
        }
        let Some(rib_curve) = edge::curve(pseudo.brep(), rib)?.cloned() else {
            return Ok(());
        };
        let rib_ivl = edge::interval(pseudo.brep(), rib)?;
        let (Some(rib_start), Some(rib_end)) = (
            edge::start_vertex(pseudo.brep(), rib)?,
            edge::end_vertex(pseudo.brep(), rib)?,
        ) else {
            return Ok(());
        };
        let rib_start_pt = pseudo.vertex_point(rib_start)?;
        let rib_end_pt = pseudo.vertex_point(rib_end)?;
        let Some(rib_prim) = eu1::primary_edgeuse(pseudo.brep(), rib)? else {
            return Ok(());
        };
        let Some(geom_id) = pseudo.fillet_edgeuse(rib_prim)?.fillet_geom() else {
            return Ok(());
        };
        let rib_uv = eu1::uv_trim_curve(pseudo.brep(), rib_prim)?.0.cloned();
        let fillet_surface = pseudo.geom(geom_id)?.fillet_surface(None)?.cloned();

        let origin = vertex::point(target, corner_vertex)?;
        let tol_3d = self.approx_tol_3d;
        let ang_tol_cos = det::cos(self.tangency_tol_radians);
        let cap_normal = plane_normal_at(k, &cap, origin)?;

        let Some(hit) = find_step_wall_crossing(
            k,
            target,
            pseudo,
            [e_second, e_first],
            corner_vertex,
            origin,
            &cap_normal,
            &rib_curve,
            &rib_ivl,
            [rib_start_pt, rib_end_pt],
            tol_3d,
            ang_tol_cos,
        )?
        else {
            return Ok(());
        };

        // Determine which endpoint of `rib` lies on `e_side` (`end_on_step`) vs outside `P`
        // (`end_outside`), from the endpoints of `hit.side_cap_edge`.
        let (Some(sc_start), Some(sc_end)) = (
            edge::start_vertex(pseudo.brep(), hit.side_cap_edge)?,
            edge::end_vertex(pseudo.brep(), hit.side_cap_edge)?,
        ) else {
            return Ok(());
        };
        let end_on_step = if sc_start == rib_start || sc_end == rib_start {
            rib_start
        } else if sc_start == rib_end || sc_end == rib_end {
            rib_end
        } else {
            return Ok(());
        };
        let end_outside = if end_on_step == rib_start {
            rib_end
        } else {
            rib_start
        };
        let on_vertex = if sc_start == end_on_step {
            sc_end
        } else {
            sc_start
        };
        let step_is_tail = end_on_step == rib_end;

        // Create split vertex v_cross at p_cross on e_wall.
        let v_cross = pseudo.brep_mut().add_vertex(hit.p_cross)?;
        pseudo.insert_fillet_vertex(v_cross, FilletVertex::new(k, Some(corner)));
        {
            let record = pseudo.fillet_vertex_mut(v_cross)?;
            record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(hit.e_wall)));
            record.set_fillet_vertex_type(FilletVertexType::Precomputed);
            record.set_status(FilStatus::Processed);
        }
        self.vertices.push(v_cross);

        // Trim `rib` 3D curve into first half [min, t_rib_cross] and second half [t_rib_cross, max].
        let mut rib_first_3d = rib_curve.copy(k)?;
        let mut first_ivl = Extent1d::from_min_max(rib_ivl.min(), hit.t_rib_cross);
        rib_first_3d.trim(k, &mut first_ivl, TrimMode::Notify)?;
        let mut rib_second_3d = rib_curve;
        let mut second_ivl = Extent1d::from_min_max(hit.t_rib_cross, rib_ivl.max());
        rib_second_3d.trim(k, &mut second_ivl, TrimMode::Notify)?;

        // Split UV trim curve on fillet_surface if present.
        let (uv_first, uv_second) = match (rib_uv, fillet_surface) {
            (Some(uv), Some(fs)) => {
                split_rib_uv_curve(k, &uv, &fs, hit.p_cross, rib_start_pt, rib_end_pt, tol_3d)?
            }
            _ => (None, None),
        };

        let (cap_verts, cap_3d, cap_uv, step_verts, step_3d, step_uv) = if step_is_tail {
            (
                (end_outside, v_cross),
                rib_first_3d,
                uv_first,
                (v_cross, end_on_step),
                rib_second_3d,
                uv_second,
            )
        } else {
            (
                (v_cross, end_outside),
                rib_second_3d,
                uv_second,
                (end_on_step, v_cross),
                rib_first_3d,
                uv_first,
            )
        };

        // Helper closure-free build of each rib piece in `pseudo`.
        let rib_cap =
            build_split_rib_edge(k, pseudo, corner, geom_id, cap_verts, cap_3d, cap_uv, None)?;
        let rib_step = build_split_rib_edge(
            k,
            pseudo,
            corner,
            geom_id,
            step_verts,
            step_3d,
            step_uv,
            Some(hit.step_face),
        )?;

        // Build `on_step` replacing `hit.side_cap_edge` to close the cap loop head-to-tail:
        // Case 1 (side_cap_edge is edges[1]): edges[0]=rib_cap(end_outside->v_cross), edges[1]=on_step(v_cross->on_vertex)
        // Case 2 (side_cap_edge is edges[2]): edges[0]=rib_cap(v_cross->end_outside), edges[2]=on_step(on_vertex->v_cross)
        let on_step_verts = if hit.cap_edge_index == 1 {
            (v_cross, on_vertex)
        } else {
            (on_vertex, v_cross)
        };
        let on_step_pts = if hit.cap_edge_index == 1 {
            (hit.p_cross, origin)
        } else {
            (origin, hit.p_cross)
        };
        let mut on_step_curve = hit.wall_b_spline;
        let mut trim_ivl = Extent1d::from_min_max(
            hit.t_wall_corner.min(hit.t_wall_cross),
            hit.t_wall_corner.max(hit.t_wall_cross),
        );
        on_step_curve.trim(k, &mut trim_ivl, TrimMode::Notify)?;
        let check_ivl = on_step_curve.natural_interval();
        let p_min = on_step_curve.evaluate_point(k, check_ivl.min())?;
        let p_max = on_step_curve.evaluate_point(k, check_ivl.max())?;
        if p_min.distance(on_step_pts.1) + p_max.distance(on_step_pts.0)
            < p_min.distance(on_step_pts.0) + p_max.distance(on_step_pts.1)
        {
            on_step_curve.reverse_parameterization(k, &check_ivl)?;
        }
        let on_step =
            pseudo.make_fillet_edge(Some(on_step_verts.0), Some(on_step_verts.1), Some(corner))?;
        {
            let fe = pseudo.fillet_edge_mut(on_step)?;
            fe.set_fillet_edge_type(FilletEdgeType::OnEdge);
            fe.set_original_edge(Some(hit.e_wall));
            fe.set_original_face(Some(hit.wall_face));
            fe.set_status(FilStatus::Processed);
        }
        let on_step_ivl = on_step_curve.natural_interval();
        set_edge_curve(pseudo.brep_mut(), on_step, Some(on_step_curve))?;
        edge::set_interval(pseudo.brep_mut(), on_step, &on_step_ivl)?;

        // Update corner edges and remove old unsplit `rib` + `hit.side_cap_edge` from `pseudo` & `geom.side_eus`.
        if let Some(slot) = self.edges.get_mut(0) {
            *slot = rib_cap;
        }
        if let Some(slot) = self.edges.get_mut(hit.cap_edge_index) {
            *slot = on_step;
        }
        pseudo
            .geom_mut(geom_id)?
            .side_eus
            .retain(|&eu| eu != rib_prim);
        pseudo.delete_wire_fillet_edge(k, rib)?;
        pseudo.delete_wire_fillet_edge(k, hit.side_cap_edge)?;
        let _ = rib_step;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct StepEdgeHit;

impl SolutionObject for StepEdgeHit {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Other
    }
}

struct StepWallCrossing {
    cap_edge_index: usize,
    side_cap_edge: EdgeId,
    step_face: FaceId,
    e_wall: EdgeId,
    wall_face: FaceId,
    wall_b_spline: Curve,
    t_rib_cross: f64,
    t_wall_cross: f64,
    t_wall_corner: f64,
    p_cross: Point3,
}

fn plane_normal_at(k: &Kernel, surface: &Surface, point: Point3) -> Result<Vec3> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    surface
        .evaluate_normal(k, foot.result_uv, Side::Left, Side::Left)?
        .unitize()
}

#[allow(clippy::too_many_arguments)]
fn find_step_wall_crossing(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    side_cap_edges: [EdgeId; 2],
    corner_vertex: VertexId,
    origin: Point3,
    cap_normal: &Vec3,
    rib_curve: &Curve,
    rib_ivl: &Extent1d,
    rib_endpoints: [Point3; 2],
    tol_3d: f64,
    ang_tol_cos: f64,
) -> Result<Option<StepWallCrossing>> {
    for (offset, side_cap_edge) in side_cap_edges.into_iter().enumerate() {
        let cap_edge_index = offset + 1;
        let fe = pseudo.fillet_edge(side_cap_edge)?;
        if fe.fillet_edge_type() != FilletEdgeType::OnEdge {
            continue;
        }
        let (Some(e_side), Some(face_side)) = (fe.original_edge(), fe.original_face()) else {
            continue;
        };
        let side_faces = edge::faces(target, e_side, None)?;
        let [f0, f1] = side_faces.as_slice() else {
            continue;
        };
        let step_face = if *f0 == face_side {
            *f1
        } else if *f1 == face_side {
            *f0
        } else {
            continue;
        };
        let Some(step_surf) = crate::topology::face::p2::surface(target, step_face)? else {
            continue;
        };
        if !step_surf.is_planar(k, tol_3d)?.is_planar {
            continue;
        }
        let step_domain = step_surf.natural_uv_domain_with_nurb(k)?;
        let step_foot = step_surf.drop_point::<NoObject>(
            k,
            origin,
            &step_domain,
            &DropPointOptions::default(),
        )?;
        if !step_foot.success || step_foot.gap > tol_3d {
            continue;
        }
        let Ok(step_normal) = step_surf
            .evaluate_normal(k, step_foot.result_uv, Side::Left, Side::Left)?
            .unitize()
        else {
            continue;
        };
        if step_normal.dot(*cap_normal).abs() < ang_tol_cos {
            continue;
        }
        for e_wall in vertex::edges(target, corner_vertex, Some(step_face))? {
            if e_wall == e_side {
                continue;
            }
            let wall_faces = edge::faces(target, e_wall, None)?;
            let [wf0, wf1] = wall_faces.as_slice() else {
                continue;
            };
            let wall_face = if *wf0 == step_face {
                *wf1
            } else if *wf1 == step_face {
                *wf0
            } else {
                continue;
            };
            let Some(orig_wall_curve) = target.edge(e_wall)?.curve.as_ref() else {
                continue;
            };
            let wall_b_spline = orig_wall_curve.copy(k)?;
            if !wall_b_spline.is_kind_of(BSPLINE_CURVE_TYPE) {
                continue;
            }
            let wall_ivl = edge::interval(target, e_wall)?;
            let t_wall_corner = if edge::start_vertex(target, e_wall)? == Some(corner_vertex) {
                wall_ivl.min()
            } else if edge::end_vertex(target, e_wall)? == Some(corner_vertex) {
                wall_ivl.max()
            } else {
                continue;
            };
            let solutions = rib_curve.global_curve_intersect::<StepEdgeHit>(
                k,
                rib_ivl,
                &wall_b_spline,
                &wall_ivl,
                tol_3d,
                &CurveIntersectOptions::default(),
            )?;
            for sol in solutions.as_slice() {
                let t_rib = sol.start.param(0)?;
                let t_wall = sol.start.param(1)?;
                let p_rib = rib_curve.evaluate_point(k, t_rib)?;
                let p_wall = wall_b_spline.evaluate_point(k, t_wall)?;
                if p_rib.distance(p_wall) > tol_3d {
                    continue;
                }
                if p_rib.distance(rib_endpoints[0]) <= tol_3d
                    || p_rib.distance(rib_endpoints[1]) <= tol_3d
                    || p_rib.distance(origin) <= tol_3d
                {
                    continue;
                }
                return Ok(Some(StepWallCrossing {
                    cap_edge_index,
                    side_cap_edge,
                    step_face,
                    e_wall,
                    wall_face,
                    wall_b_spline,
                    t_rib_cross: t_rib,
                    t_wall_cross: t_wall,
                    t_wall_corner,
                    p_cross: p_rib,
                }));
            }
        }
    }
    Ok(None)
}

fn split_rib_uv_curve(
    k: &Kernel,
    uv: &Curve,
    fillet_surface: &Surface,
    p_cross: Point3,
    rib_start_pt: Point3,
    rib_end_pt: Point3,
    tol_3d: f64,
) -> Result<(Option<Curve>, Option<Curve>)> {
    let fs_domain = fillet_surface.natural_uv_domain_with_nurb(k)?;
    let foot = fillet_surface.drop_point::<NoObject>(
        k,
        p_cross,
        &fs_domain,
        &DropPointOptions::default(),
    )?;
    if !foot.success || foot.gap > tol_3d * 10.0 {
        return Ok((None, None));
    }
    let uv_ivl = uv.natural_interval();
    let uv_target = Point3::new(foot.result_uv.x, foot.result_uv.y, 0.0);
    let dropped = uv.drop_point(
        k,
        &uv_ivl,
        uv_target,
        None,
        crate::math::BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success || dropped.parameter <= uv_ivl.min() || dropped.parameter >= uv_ivl.max() {
        return Ok((None, None));
    }
    let uv_min = uv.evaluate_point(k, uv_ivl.min())?;
    let p_uv_min = fillet_surface.evaluate_point(k, Point2::new(uv_min.x, uv_min.y))?;
    let same_dir = p_uv_min.distance(rib_start_pt) <= p_uv_min.distance(rib_end_pt);
    let mut head = uv.copy(k)?;
    let mut head_ivl = Extent1d::from_min_max(uv_ivl.min(), dropped.parameter);
    head.trim(k, &mut head_ivl, TrimMode::Notify)?;
    let mut tail = uv.copy(k)?;
    let mut tail_ivl = Extent1d::from_min_max(dropped.parameter, uv_ivl.max());
    tail.trim(k, &mut tail_ivl, TrimMode::Notify)?;
    if same_dir {
        Ok((Some(head), Some(tail)))
    } else {
        Ok((Some(tail), Some(head)))
    }
}

#[allow(clippy::too_many_arguments)]
fn build_split_rib_edge(
    _k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    geom_id: crate::blend::fillet_geom::p1::FilletGeomId,
    verts: (VertexId, VertexId),
    curve: Curve,
    uv_curve: Option<Curve>,
    orig_face: Option<FaceId>,
) -> Result<EdgeId> {
    let e = pseudo.make_fillet_edge(Some(verts.0), Some(verts.1), Some(corner))?;
    {
        let fe = pseudo.fillet_edge_mut(e)?;
        fe.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        fe.set_original_face(orig_face);
        fe.set_status(FilStatus::Processed);
    }
    let prim = need(
        eu1::primary_edgeuse(pseudo.brep(), e)?,
        "split end rib without primary edge use",
    )?;
    pseudo.set_edgeuse_fillet_geom(prim, Some(geom_id))?;
    let ivl = curve.natural_interval();
    set_edge_curve(pseudo.brep_mut(), e, Some(curve))?;
    pseudo.set_uv(prim, uv_curve)?;
    edge::set_interval(pseudo.brep_mut(), e, &ivl)?;
    pseudo.geom_mut(geom_id)?.add_side_fillet_edgeuse(prim);
    Ok(e)
}

/// The cap P of an End cut at its vertex: the plane through `vertex` where the round of
/// `solver` (the blended edge use `fil_eu`'s, between `faces`) ends ([`end_cap`]: square to
/// the edge there unless a face's end leans across that plane), sized past every point of
/// the side faces, as `MakeEndAtSmoothVertex` makes it. The round's radius is the largest of
/// the solver's offsets; a face's end is a crease where its faces meet at more than the
/// corner's 3D tolerance over that radius (a tangent end is rolled over instead).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the blended edge or its curve; those of the evaluation, the
/// unitizations, the tight boxes and the plane's NURB.
pub(crate) fn end_cap_surface(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solver: &crate::blend::fillet_solver::p1::FilletSolver,
    fil_eu: EdgeuseId,
    vertex: VertexId,
    faces: [FaceId; 2],
) -> Result<Surface> {
    let nul = |why: &'static str| missing_defect(OP, why);
    let e = eu1::edge(target, fil_eu)?.ok_or_else(|| {
        nul("the blended edge use has no edge, though its solver was made for that edge")
    })?;
    let ivl = edge::interval(target, e)?;
    let at_start = edge::start_vertex(target, e)? == Some(vertex);
    let curve = edge::curve(target, e)?.ok_or_else(|| {
        nul("the blended edge has no curve, though its solver's rails were set up along it")
    })?;
    let pv = curve.evaluate(
        k,
        if at_start { ivl.min() } else { ivl.max() },
        1,
        true,
        true,
    )?;
    let origin = vertex::point(target, vertex)?;
    let tangent = pv
        .get(1)
        .copied()
        .ok_or_else(|| {
            nul(
                "the edge curve's evaluation asked for its first derivative returned no \
                 tangent, though it returns the point and each derivative asked for",
            )
        })?
        .unitize()?;
    // the round's radius, and the angle at which a face's end is a crease, not a tangent
    // edge the rail rolls over: the corner's 3D tolerance over the radius
    let mut radius: f64 = 0.0;
    for slot in solver.surfaces.iter().flatten() {
        radius = radius.max(slot.surface.offset_distance().abs());
    }
    let crease_rad = if radius > 0.0 {
        corner.approx_tol_3d / radius
    } else {
        corner.tangency_tol_radians
    };
    let at = EndAt {
        vertex,
        fil_eu,
        blended: e,
        faces,
        tangent,
        onto: if at_start { tangent } else { -tangent },
        radius,
        crease_rad,
        tol_3d: corner.approx_tol_3d,
        tangent_cos: det::cos(corner.tangency_tol_radians),
    };
    let normal = end_cap(k, target, &at)?;
    cap_plane_through(k, target, faces, origin, normal)
}

/// The plane through `origin` square to `normal`, as a cap of the round between `faces`:
/// its extent past every point of the side faces from `origin` (the blend lies between
/// them), with its NURB made, as `MakeEndAtSmoothVertex` sizes its cap.
///
/// # Errors
/// Those of the unitizations, the tight boxes and the plane's NURB.
pub(crate) fn cap_plane_through(
    k: &Kernel,
    target: &mut Brep,
    faces: [FaceId; 2],
    origin: Point3,
    normal: Vec3,
) -> Result<Surface> {
    let mut x = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    x = x - normal * x.dot(normal);
    x = x.unitize()?;
    let y = normal.cross(x).unitize()?;
    let mut reach: f64 = 0.0;
    for &f in &faces {
        let bbox = crate::query::face::p3::calculate_tight_bounding_box(k, &mut *target, f)?;
        reach = reach.max(bbox.min().distance(origin));
        reach = reach.max(bbox.max().distance(origin));
    }
    reach *= 2.0;
    let uv_domain = Extent2d::from_bounds(-reach, -reach, 2.0 * reach, 2.0 * reach);
    let mut plane = Plane::new(origin, x, y, Vec2::new(1.0, 1.0), &uv_domain);
    plane.make_nurb()?;
    Ok(Surface::from(plane))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crease_exceeds_angle_clamps_unit_dot_overshoot() {
        let n0 = Vec3::new(1.0, 1.0, 1.0).unitize().unwrap();
        let n1 = Vec3::new(1.0, -1.0, 0.0).unitize().unwrap();
        let b0 = n1;
        let b1 = n0;
        assert!(n0.dot(n1) >= 0.0, "expected non-negative normal dot");
        assert!(b1.dot(n0) > 1.0, "expected 1-ULP overshoot on dot product");
        assert!(crease_exceeds_angle(n0, n1, b0, b1, 1.0_f64.to_radians()));

        // Smooth edge: parallel normals, opposite binormals orthogonal to normals.
        assert!(!crease_exceeds_angle(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            1.0_f64.to_radians(),
        ));

        // Obtuse edge (> 90 deg) is always a crease.
        assert!(crease_exceeds_angle(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, -0.5, -0.5).unitize().unwrap(),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            80.0_f64.to_radians(),
        ));

        // Moderate 30 deg crease.
        let a = 30.0_f64.to_radians();
        let (s, c) = (det::sin(a), det::cos(a));
        let n_tilted = Vec3::new(s, 0.0, c);
        let b_tilted = Vec3::new(-c, 0.0, s);
        assert!(crease_exceeds_angle(
            Vec3::new(0.0, 0.0, 1.0),
            n_tilted,
            Vec3::new(1.0, 0.0, 0.0),
            b_tilted,
            10.0_f64.to_radians(),
        ));
        assert!(!crease_exceeds_angle(
            Vec3::new(0.0, 0.0, 1.0),
            n_tilted,
            Vec3::new(1.0, 0.0, 0.0),
            b_tilted,
            45.0_f64.to_radians(),
        ));
    }
}
