//! Tight-corner bridge (tangency-labs/solidcraft#17346 / solidcore#2546): a constant circular round of
//! radius `R` passing across a tighter same-convexity corner cylinder of radius `r < R`
//! (either a concave pocket corner or a convex outer corner). Two planar walls retain the
//! construction below; its cylinder can be inclined to the base plane (pocket floor or outer
//! top/bottom face), and `TightCornerSpec` generalizes the conic sections to drafted walls
//! using their actual contact heights and half-angle weights. One planar and one cylindrical
//! wall, or two cylindrical ones, all square to the base, use the exact smooth fan in
//! `tight_smooth`.
//!
//! Concave-over-concave and convex-over-convex are exact solid/air geometric duals: in both
//! cases, when a rolling ball of radius `R` runs along a tangent chain `W1/F -> Cr/F -> W2/F`,
//! the ball lies inside `Cr` and does not fit (`1 - R/r < 0`), while the two flanking straight
//! rounds on `W1/F` and `W2/F` still exist and their base-plane rails meet at the exact
//! sharp-corner offset point `P` on `F`. With square walls it is at distance `R` from
//! both walls `W1` and `W2`:
//!
//! - Let `n_F` be the unit ball-side normal of the base plane `F` (into air / upward on a
//!   concave pocket floor; into material / downward on a convex top face), `O_r` the point of
//!   `Cr`'s axis in `F`, and `n_1`, `n_2` (square to `n_F`) the unit ball-side normals of the
//!   flanking walls `W1`, `W2` (pointing toward `O_r`).
//! - The wall contacts on `F` are `V_1 = O_r - r n_1` and `V_2 = O_r - r n_2`; the turn angle
//!   is `theta_0 = acos(n_1 . n_2) in (0, pi)`, with half-angle cosine
//!   `c_h = cos(theta_0 / 2) = ||n_1 + n_2|| / 2` and unit bisector
//!   `b = (n_1 + n_2) / ||n_1 + n_2||`.
//! - The virtual sharp corner is `V_0 = O_r - (r / c_h) b`, the base apex is
//!   `P = O_r + ((R - r) / c_h) b`, and the wall rail ends on `Cr` are `U_i = V_i + R n_F`.
//! - The corner surface is the one a ball of radius `r` rolls out while it touches both flanking
//!   rounds (#42251): an exact rational Bézier patch of degree `(2, 8)`
//!   (`TightCornerSpec::ball_patch_from_points`), from the arc `U_1 -> U_2` on `Cr` (`v = 0`) to
//!   the pole `P` (`v = 1`). It bends no tighter than `r` anywhere, so a wall thinner than `r`
//!   can be offset from it.
//! - Before #42251 it was the degree-(2, 2) patch with this `3 x 3` control net, which bodies
//!   saved then still hold, and which still stands in where the ball surface's own net would fail
//!   the validity check (`TightCornerSpec::patch_from_points`). Its sides and the tangent
//!   planes along them are the ball surface's, but between them it bends tighter than `r`
//!   (1.77 mm where `r = 2.5` and `R = 6`):
//!   - `v = 0` (arc on `Cr` at offset `R` along `n_F`): `[U_1, V_0 + R n_F, U_2]`, weights `[1, c_h, 1]`
//!   - `v` middle row (on `F`): `[V_1, V_0, V_2]`, weights `[1/sqrt(2), c_h/sqrt(2), 1/sqrt(2)]`
//!   - `v = 1` (degenerate pole on `F`): `[P, P, P]`, weights `[1, c_h, 1]`
//!
//! Properties of both, proved by direct algebra (zero approximation error):
//! 1. Along `v = 0`, the patch lies on the cylinder `Cr` at offset `R` and meets `Cr` with exact
//!    G1 continuity (`dS/dv` is purely along `-n_F`).
//! 2. Along `u = 0` and `u = 1`, the seam curves are the exact rational quadratic planar
//!    quarter-ellipses `[U_i, V_i, P]` (weights `[1, 1/sqrt(2), 1]`), lying identically on the
//!    flanking `R`-cylinders and meeting them with exact G1 continuity (the same tangent planes;
//!    the old patch's `dS/du` is purely along each cylinder's ruling, the ball surface's is not).
//! 3. At the pole `v = 1`, the limiting tangent plane is the base plane `F` (exact G1 to `F`),
//!    with strictly regular non-folding normal throughout `(0, 1) x (0, 1)`.
//! 4. At `R = r`, `P = O_r` and the patch coincides identically with the exact corner sphere of
//!    radius `r` about `O_r + r n_F`; as `r -> 0+`, it limits continuously to the sharp mitre.
//!
//! A chamfer of distance `R` along the same chain (#12127) is the round's chord: its section is
//! the straight segment between the round's two feet, so its rails are the round's. Past `r`
//! its rail on the base is the walls' offset by `R`, which comes to the sharp corner `P`, and
//! its rail on `Cr` stays the arc at depth `R`. Its corner is the chord surface of these
//! patches, ruled from that arc straight to `P` (`TightCornerSpec::chord_patch_for_rails`): an
//! exact oblique cone, apex `P`, degree `(2, 1)`, rows `[U_1, V_0 + R n_F, U_2]` and `[P, P, P]`,
//! both weighted `[1, c_h, 1]`. Its seams `U_i -> P` are straight and lie on the flanking chamfer
//! planes, which are its tangent planes there (G1), with linear UV trims on both. At `R = r` it
//! is the chamfer's right cone over the arc with its apex on the base, as built without the
//! bridge.
//!
//! Not upstream. No recursion.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::blend::blend_corner::ball::BallSolvers;
use crate::blend::blend_corner::proved_trim::{lifted_trim, proved_trim_gap};
use crate::blend::blend_corner::tight_smooth::circular_flank_length;
pub use crate::blend::blend_corner::tight_spec::TightCornerSpec;
use crate::blend::blend_corner::tight_spec::{
    CylindricalCornerOffsets, TightCornerSupports, ORTHO_TOL,
};
use crate::blend::blend_corner::{BlendCorner, BlendCornerEvent, BlendEnd, BlendTurn};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletEdgeType, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_solver::p2::store_parts;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::global_solver::SolverOperation;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
#[cfg(test)]
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP_BRIDGE: &str = "blend::blend_corner::tight_corner";

/// Active tight-corner corner bridge detected during corner classification: links a tight
/// same-convexity cylinder solver (`bridge_solver`, radius `r < R`) to its two flanking
/// wall round solvers (`flank_solvers`, radius `R`) across their shared `base_face`, with
/// geometric room proved on `base_face`, both flanking edges, both cylinder seam edges, and the
/// corner cylinder.
#[derive(Debug, Clone)]
pub struct TightCornerBridge {
    /// Exact corner geometry (`wall_normals[0]` at `vertices[0]`, `wall_normals[1]` at `vertices[1]`).
    pub spec: TightCornerSpec,
    /// Actual curved-wall offsets, absent for the unchanged two-plane fan.
    pub curved: Option<CylindricalCornerOffsets>,
    /// Distance consumed along each flank, measured on its actual line or circle.
    pub setbacks: [f64; 2],
    /// Solver on the tight cylinder / base arc edge.
    pub bridge_solver: FilletSolverId,
    /// Flanking wall-edge solvers `[s_0, s_1]` at `[vertices[0], vertices[1]]`.
    pub flank_solvers: [FilletSolverId; 2],
    /// Target vertices `[v_start, v_end]` of the tight cylinder arc edge.
    pub vertices: [VertexId; 2],
    /// Flanking wall edges `[fe_0, fe_1]` in `target`.
    pub flank_edges: [EdgeId; 2],
    /// Exact line or circular arc lengths of `flank_edges` (for cross-bridge room checks on shared edges).
    pub flank_edge_lengths: [f64; 2],
    /// Shared base plane face in `target`.
    pub base_face: FaceId,
    /// Corner cylinder face in `target`.
    pub cyl_face: FaceId,
    /// Flanking wall faces `[f_wall_0, f_wall_1]` in `target`.
    pub wall_faces: [FaceId; 2],
    /// Whether rail 0 of `bridge_solver` rolls on `base_face` (else rail 1).
    pub base_is_rail0: bool,
    /// For each flanking solver, whether rail 0 rolls on `base_face` (else rail 1).
    pub flank_base_is_rail0: [bool; 2],
    /// Construction tolerance (`approx_tol_3d`).
    pub tol: f64,
    /// Whether the three solvers are chamfers (#12127): the corner is then the chord surface
    /// of the round's patch, the cone from the arc on `Cr` to `P`
    /// ([`TightCornerSpec::chord_patch_for_rails`]), and its seams the straight `U_i -> P`.
    pub chord: bool,
}

/// Per-corner state carried on each of the two [`BlendCornerEvent::TightCornerJoin`] corners
/// flanking a [`TightCornerBridge`].
#[derive(Debug, Clone)]
pub struct TightCornerJoin {
    /// Shared tight-corner bridge geometry.
    pub bridge: Arc<TightCornerBridge>,
    /// Which end of the tight cylinder arc this Join sits on (`0` = `vertices[0]`, `1` = `vertices[1]`).
    pub side: usize,
}

impl TightCornerBridge {
    /// Returns [`Self::spec`] oriented so `u = 0` matches `pseudo`'s cylinder rail start vertex.
    #[must_use]
    pub fn oriented_spec(&self, u_reversed: bool) -> TightCornerSpec {
        if !u_reversed {
            return self.spec;
        }
        let [n0, n1] = self.spec.wall_normals;
        TightCornerSpec {
            wall_normals: [n1, n0],
            ..self.spec
        }
    }

    /// Returns [`Self::wall_faces`] oriented so index `0` matches `u = 0` and index `1` matches
    /// `u = 1` on `pseudo`'s cylinder rail.
    #[must_use]
    pub const fn oriented_wall_faces(&self, u_reversed: bool) -> [FaceId; 2] {
        let [w0, w1] = self.wall_faces;
        if u_reversed {
            [w1, w0]
        } else {
            [w0, w1]
        }
    }
}

/// Drops `point` onto `surface`, projecting analytically onto infinite planes so an apex or
/// wall contact outside a trimmed face still yields an exact UV for downstream overflow checks.
fn drop_on_surface(k: &Kernel, surface: &Surface, point: Point3) -> Result<Option<Point2>> {
    if let SurfaceKind::Plane(plane) = surface.kind() {
        return Ok(Some(plane.project_point_to_uv_domain(point)));
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    Ok(dropped.success.then_some(dropped.result_uv))
}

/// Classifies `base` as a [`BlendQuadric`] near `point`, returning `Ok(None)` when the surface
/// is not a clean natural quadric (propagating cancellation / unported errors).
fn classify_base_quadric(
    k: &Kernel,
    base: &Surface,
    point: Point3,
    tol: f64,
) -> Result<Option<BlendQuadric>> {
    let Some(uv) = drop_on_surface(k, base, point)? else {
        return Ok(None);
    };
    match BlendQuadric::from_surface(k, base, uv, tol) {
        Ok(q) if q.kind != QuadricKind::None => Ok(Some(q)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(None),
    }
}

/// Whether `solver` is a constant circular ball round, or a chamfer (#12127: the chord of that
/// ball's section), with equal positive offset magnitude `R`: `(R, offsets, chord)`, `chord`
/// set for the chamfer.
fn constant_equal_offset(solver: &FilletSolver) -> Result<Option<(f64, [f64; 2], bool)>> {
    let chord = match solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
    {
        Some(FilletSurfaceGeneratorType::Circular) => false,
        Some(FilletSurfaceGeneratorType::Linear) => true,
        _ => return Ok(None),
    };
    let (Some(s0), Some(s1)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let d0 = s0.surface.offset_distance();
    let d1 = s1.surface.offset_distance();
    let r = d0.abs();
    let tol = solver.approx_tol_3d.max(EFF_ZERO);
    if !(r.is_finite() && r > EFF_ZERO && (d1.abs() - r).abs() <= tol) {
        return Ok(None);
    }
    Ok(Some((r, [d0, d1], chord)))
}

/// Returns the unique edge at `v` shared by `face_a` and `face_b` (the vertical tangent seam
/// between a flanking wall plane and the vertical corner cylinder), or `None` if zero or more
/// than one such edge exists.
fn find_single_seam_edge(
    target: &Brep,
    v: VertexId,
    face_a: FaceId,
    face_b: FaceId,
) -> Result<Option<EdgeId>> {
    let mut found = None;
    for e in vertex::edges(target, v, None)? {
        let Some(prim) = eu1::primary_edgeuse(target, e)? else {
            continue;
        };
        let Some(rad) = eu1::radial(target, prim)? else {
            continue;
        };
        if let (Some(fa), Some(fb)) = (eu1::face(target, prim)?, eu1::face(target, rad)?) {
            if (fa == face_a && fb == face_b) || (fa == face_b && fb == face_a) {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(e);
            }
        }
    }
    Ok(found)
}

/// Whether `edge_id` is a straight line segment on its own parameter interval (works both
/// before and after `create_smooth_edge_sequence` replaces the curve with a joined chain),
/// returning its chord length when straight.
fn straight_edge_length(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    tol: f64,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    let chord = p1 - p0;
    let len = chord.length();
    if len <= tol {
        return Ok(None);
    }
    let dir = chord * (1.0 / len);
    for frac in [0.125, 0.25, 0.5, 0.75, 0.875] {
        let p = curve.evaluate_point(k, ivl.evaluate(frac))?;
        let rel = p - p0;
        let perp = rel - dir * rel.dot(dir);
        if perp.length() > tol {
            return Ok(None);
        }
    }
    Ok(Some(len))
}

/// Whether `point` classifies inside `face`'s trimmed domain (`strictly_inside` requires
/// `PointClassType::Face`, excluding boundary edges/vertices; otherwise any non-`Unknown` hit
/// accepts contacts lying on a trim edge such as `U_i` on the vertical tangent seam).
fn contact_in_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    point: Point3,
    strictly_inside: bool,
) -> Result<bool> {
    let zone = face2::tolerance(target, face)?;
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        face,
        point,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(if strictly_inside {
        class.point_class() == PointClassType::Face
    } else {
        class.point_class() != PointClassType::Unknown
    })
}

/// Unit tangent direction of `edge_id` leaving vertex `v` into the interior of the edge.
fn edge_tangent_leaving(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    v: VertexId,
) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let (start_v, end_v) = edge::start_end_vertices(target, edge_id)?;
    let (param, sign) = if start_v == Some(v) {
        (ivl.min(), 1.0)
    } else if end_v == Some(v) {
        (ivl.max(), -1.0)
    } else {
        return Ok(None);
    };
    let pv = curve.evaluate(k, param, 1, true, true)?;
    let Some(&deriv) = pv.get(1) else {
        return Ok(None);
    };
    if deriv.length() <= EFF_ZERO {
        return Ok(None);
    }
    Ok(Some((deriv * sign).unitize()?))
}

/// Strict dihedral convexity of a manifold edge bounding solid material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeConvexity {
    /// Material wedge spans more than a half turn (e.g. pocket floor).
    Concave,
    /// Material wedge spans less than a half turn (e.g. box top perimeter).
    Convex,
}

/// Read-only convexity classification on `edge_id` at its midpoint: returns `Some(Concave)`
/// or `Some(Convex)` for a manifold edge bounding solid material with a non-tangent dihedral
/// angle, or `None` for a sheet/wire/tangent edge, without modifying `target`.
pub(crate) fn edge_convexity_readonly(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
) -> Result<Option<EdgeConvexity>> {
    let mut mat_eu = None;
    for u in edge::edgeuses(target, edge_id, None, None)? {
        if !eu1::is_loop_edgeuse(target, u)? {
            continue;
        }
        let Some(shell) = eu1::shell(target, u)? else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(target, shell)? else {
            continue;
        };
        if target.region(region)?.is_void() != 0 {
            continue;
        }
        mat_eu = Some(u);
        break;
    }
    let Some(eu) = mat_eu else {
        return Ok(None);
    };
    let Some(rad) = eu1::radial(target, eu)? else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let pv = curve.evaluate(k, ivl.evaluate(0.5), 1, true, true)?;
    let (Some(&pt), Some(&raw_tan)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    if raw_tan.length() <= EFF_ZERO {
        return Ok(None);
    }

    let eval_side = |u: crate::topology::EdgeuseId| -> Result<Option<(Vec3, Vec3)>> {
        let Some(f) = eu1::face(target, u)? else {
            return Ok(None);
        };
        let Some(fu) = eu1::faceuse(target, u)? else {
            return Ok(None);
        };
        let Some(surf) = face2::surface(target, f)? else {
            return Ok(None);
        };
        let Some(uv) = drop_on_surface(k, surf, pt)? else {
            return Ok(None);
        };
        let mut normal = surf.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        if target.faceuse(fu)?.orientation == OrientType::Opposite {
            normal = -normal;
        }
        let tan = if eu1::orientation(target, u)? == OrientType::Opposite {
            -raw_tan
        } else {
            raw_tan
        };
        let binormal = normal.cross(tan);
        if normal.length() <= EFF_ZERO || binormal.length() <= EFF_ZERO {
            return Ok(None);
        }
        Ok(Some((normal.unitize()?, binormal.unitize()?)))
    };

    let (Some((n1, b1)), Some((n2, b2))) = (eval_side(eu)?, eval_side(rad)?) else {
        return Ok(None);
    };
    let first_dot = n2.dot(b1);
    let second_dot = n1.dot(b2);
    if !first_dot.is_finite() || !second_dot.is_finite() {
        return Ok(None);
    }
    if first_dot < -EFF_ZERO && second_dot < -EFF_ZERO {
        Ok(Some(EdgeConvexity::Concave))
    } else if first_dot > EFF_ZERO && second_dot > EFF_ZERO {
        Ok(Some(EdgeConvexity::Convex))
    } else {
        Ok(None)
    }
}

/// Detects whether `bridge_solver_id` qualifies as a tight-corner bridge (concave-over-concave
/// or convex-over-convex) flanked at both ends by same-size, same-convexity, same-kind wall
/// blends on the shared base plane (constant circular rounds, or equal chamfers, #12127: all
/// three of one kind), derives its exact corner geometry directly from the four actual faces,
/// and proves single-corner geometric room (`P` strictly inside `base_face`, `setback` inside
/// both flanking edges, `U_i` inside both cylinder seam edges and wall faces, and the top arc
/// midpoint inside `cyl_face`). A chamfer is also declined while its `setback` is within the fit
/// margin (a thousand of the arc edge's tolerances): `setback > 0` is an open bound, honoured
/// less the fit margin as every open bound of the blend is.
///
/// `incident` returns all live solvers incident to a target vertex as `(id, rolls_a_ball,
/// solver_ref)`; the caller passes `bridge_solver` only when it rolls a ball too (equal
/// offsets to `EFF_ZERO`, `ball_regular::rolls_a_ball`). Any vertex with other than one
/// non-bridge solver, or with one that does not roll a ball, is cleanly declined (`Ok(None)`).
///
/// # Errors
///
/// Cancellation, unported operations, or topology query failures.
pub fn detect_bridge_for_solver<'s>(
    k: &Kernel,
    target: &mut Brep,
    bridge_solver_id: FilletSolverId,
    bridge_solver: &FilletSolver,
    incident: &dyn Fn(VertexId) -> Vec<(FilletSolverId, bool, &'s FilletSolver)>,
) -> Result<Option<TightCornerBridge>> {
    let Some((big_r, [d0, d1], chord)) = constant_equal_offset(bridge_solver)? else {
        return Ok(None);
    };
    let tol = bridge_solver
        .approx_tol_3d
        .max(target.tolerance())
        .max(1e-6);
    let (Some(eu0), Some(eu1)) = (bridge_solver.edgeuse(0)?, bridge_solver.edgeuse(1)?) else {
        return Ok(None);
    };
    let Some(e_m) = eu1::edge(target, eu0)? else {
        return Ok(None);
    };
    let (Some(v_start), Some(v_end)) = edge::start_end_vertices(target, e_m)? else {
        return Ok(None);
    };
    if v_start == v_end {
        return Ok(None);
    }
    let (Some(f0), Some(f1)) = (eu1::face(target, eu0)?, eu1::face(target, eu1)?) else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let Some(curve_m) = edge::curve(target, e_m)? else {
        return Ok(None);
    };
    let ivl_m = edge::interval(target, e_m)?;
    let mid_pt = curve_m.evaluate_point(k, ivl_m.evaluate(0.5))?;
    let (Some(srf0), Some(srf1)) = (bridge_solver.surface(0)?, bridge_solver.surface(1)?) else {
        return Ok(None);
    };
    let (Some(q0), Some(q1)) = (
        classify_base_quadric(k, srf0.surface.base_surface(), mid_pt, tol)?,
        classify_base_quadric(k, srf1.surface.base_surface(), mid_pt, tol)?,
    ) else {
        return Ok(None);
    };

    let (base_is_rail0, q_base, d_base, f_base, q_cyl, d_cyl, f_cyl) = match (q0.kind, q1.kind) {
        (QuadricKind::Plane, QuadricKind::Cylinder) => (true, q0, d0, f0, q1, d1, f1),
        (QuadricKind::Cylinder, QuadricKind::Plane) => (false, q1, d1, f1, q0, d0, f0),
        _ => return Ok(None),
    };

    // Strictly tighter than R: equal-radius r == R stays on #2403 ClosedPointBall.
    let r = q_cyl.radius;
    if !(r > EFF_ZERO && r < big_r - tol) {
        return Ok(None);
    }
    let Some(convexity) = edge_convexity_readonly(k, target, e_m)? else {
        return Ok(None);
    };

    // Ball-side normals align with each solver surface's offset sign (into air on concave
    // pocket floors; into material on convex outer top/bottom faces).
    let base_normal_hint = (q_base.dir * d_base.signum()).unitize()?;
    let cyl_axis = q_cyl.dir.unitize()?;
    let axis_dot_base = cyl_axis.dot(base_normal_hint);
    if axis_dot_base.abs() <= EFF_ZERO || (chord && axis_dot_base.abs() < 1.0 - ORTHO_TOL) {
        return Ok(None);
    }
    let axis_origin_hint = q_cyl.point
        - cyl_axis * ((q_cyl.point - q_base.point).dot(base_normal_hint) / axis_dot_base);

    // Ball must sit on the inside of the r-cylinder (excludes mixed-convexity boss/rim tori,
    // whose ball rolls outside on radius r + R).
    let n_cyl_ball = (q_cyl.normal(mid_pt) * d_cyl.signum()).unitize()?;
    let radial_in =
        (axis_origin_hint - mid_pt) - cyl_axis * (axis_origin_hint - mid_pt).dot(cyl_axis);
    if (radial_in.length() - r).abs() > 10.0 * tol || radial_in.dot(n_cyl_ball) <= 0.0 {
        return Ok(None);
    }

    // Inspect both flanking corners at v_start (side 0) and v_end (side 1).
    let mut flank_solvers_opt: [Option<FilletSolverId>; 2] = [None, None];
    let mut wall_faces_opt: [Option<FaceId>; 2] = [None, None];
    let mut wall_normals_arr = [Vec3::ZERO; 2];
    let mut flank_base_flags = [false; 2];
    let mut flank_edges_opt: [Option<EdgeId>; 2] = [None, None];
    let mut flank_lengths = [0.0_f64; 2];
    let mut seam_edges_opt: [Option<EdgeId>; 2] = [None, None];
    let mut seam_lengths = [0.0_f64; 2];

    for (side, v_i) in [v_start, v_end].into_iter().enumerate() {
        let mut others = incident(v_i)
            .into_iter()
            .filter(|(sid, _, _)| *sid != bridge_solver_id);
        let Some((flank_id, is_const_circ, flank_solver)) = others.next() else {
            return Ok(None);
        };
        if others.next().is_some() || !is_const_circ {
            return Ok(None);
        }
        let Some((flank_r, [fd0, fd1], flank_chord)) = constant_equal_offset(flank_solver)? else {
            return Ok(None);
        };
        // a round's corner between rounds, a chamfer's between chamfers
        if (flank_r - big_r).abs() > tol || flank_chord != chord {
            return Ok(None);
        }
        let (Some(feu0), Some(feu1)) = (flank_solver.edgeuse(0)?, flank_solver.edgeuse(1)?) else {
            return Ok(None);
        };
        let Some(e_i) = eu1::edge(target, feu0)? else {
            return Ok(None);
        };
        if e_i == e_m || edge_convexity_readonly(k, target, e_i)? != Some(convexity) {
            return Ok(None);
        }
        let (Some(ff0), Some(ff1)) = (eu1::face(target, feu0)?, eu1::face(target, feu1)?) else {
            return Ok(None);
        };
        let (flank_base_is_rail0, f_wall, wall_rail, d_wall) = if ff0 == f_base {
            (true, ff1, 1_usize, fd1)
        } else if ff1 == f_base {
            (false, ff0, 0_usize, fd0)
        } else {
            return Ok(None);
        };
        if f_wall == f_base || f_wall == f_cyl {
            return Ok(None);
        }
        let Some(seam_e) = find_single_seam_edge(target, v_i, f_wall, f_cyl)? else {
            return Ok(None);
        };
        let Some(seam_len) = straight_edge_length(k, target, seam_e, 10.0 * tol)? else {
            return Ok(None);
        };
        let Some(wall_srf) = flank_solver.surface(wall_rail)? else {
            return Ok(None);
        };
        let v_pt = vertex::point(target, v_i)?;
        let Some(q_wall) = classify_base_quadric(k, wall_srf.surface.base_surface(), v_pt, tol)?
        else {
            return Ok(None);
        };
        let flank_len = match q_wall.kind {
            QuadricKind::Plane => straight_edge_length(k, target, e_i, 10.0 * tol)?,
            QuadricKind::Cylinder if !chord => {
                if q_wall.dir.unitize()?.cross(base_normal_hint).length() > 64.0 * f64::EPSILON {
                    return Ok(None);
                }
                let center = q_wall.point
                    - base_normal_hint * (q_wall.point - q_base.point).dot(base_normal_hint);
                circular_flank_length(k, target, e_i, center, q_wall.radius, base_normal_hint, tol)?
            }
            _ => return Ok(None),
        };
        let Some(flank_len) = flank_len else {
            return Ok(None);
        };
        let n_wall = if q_wall.kind == QuadricKind::Plane {
            (q_wall.dir * d_wall.signum()).unitize()?
        } else {
            (q_wall.normal(v_pt) * d_wall.signum()).unitize()?
        };
        // Only the construction between two planes follows a leaning cylinder.
        let square = chord || q_wall.kind != QuadricKind::Plane;
        if n_wall.dot(cyl_axis).abs() > ORTHO_TOL
            || (square && n_wall.dot(base_normal_hint).abs() > ORTHO_TOL)
        {
            return Ok(None);
        }
        // Wall plane must meet the cylinder tangentially at v_i.
        let expected_v = axis_origin_hint - n_wall * r
            + cyl_axis * (r * n_wall.dot(base_normal_hint) / axis_dot_base);
        if expected_v.distance(v_pt) > 10.0 * tol {
            return Ok(None);
        }
        if let Some(slot) = flank_solvers_opt.get_mut(side) {
            *slot = Some(flank_id);
        }
        if let Some(slot) = wall_faces_opt.get_mut(side) {
            *slot = Some(f_wall);
        }
        if let Some(slot) = wall_normals_arr.get_mut(side) {
            *slot = n_wall;
        }
        if let Some(slot) = flank_base_flags.get_mut(side) {
            *slot = flank_base_is_rail0;
        }
        if let Some(slot) = flank_edges_opt.get_mut(side) {
            *slot = Some(e_i);
        }
        if let Some(slot) = flank_lengths.get_mut(side) {
            *slot = flank_len;
        }
        if let Some(slot) = seam_edges_opt.get_mut(side) {
            *slot = Some(seam_e);
        }
        if let Some(slot) = seam_lengths.get_mut(side) {
            *slot = seam_len;
        }
    }

    let (
        [Some(fs0), Some(fs1)],
        [Some(wf0), Some(wf1)],
        [Some(fe0), Some(fe1)],
        [Some(se0), Some(se1)],
    ) = (
        flank_solvers_opt,
        wall_faces_opt,
        flank_edges_opt,
        seam_edges_opt,
    )
    else {
        return Ok(None);
    };

    // Derive the exact corner geometry directly from the four actual target face surfaces.
    let (Some(base_surf), Some(cyl_surf), Some(w0_surf), Some(w1_surf)) = (
        face2::surface(target, f_base)?,
        face2::surface(target, f_cyl)?,
        face2::surface(target, wf0)?,
        face2::surface(target, wf1)?,
    ) else {
        return Ok(None);
    };
    let support = match TightCornerSpec::derive_support_geometry(
        k,
        base_surf,
        cyl_surf,
        [w0_surf, w1_surf],
        big_r,
        base_normal_hint,
        wall_normals_arr,
        tol,
    ) {
        Ok(derived) => derived,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };

    let (spec, p_apex, curved) = match support {
        TightCornerSupports::Planar { spec, apex, .. } => (spec, apex, None),
        TightCornerSupports::Cylindrical(offsets) if !chord => {
            // Accept only after all positivity and endpoint certificates of the
            // smooth fan exist; no clipped tip torus or direct flank seam.
            match offsets.smooth_patch(false) {
                Ok(_) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            }
            (
                offsets.frame(),
                offsets.join_at_offset(big_r)?,
                Some(offsets),
            )
        }
        TightCornerSupports::Cylindrical(_) => return Ok(None),
    };

    // Arc must lie on the minor corner side (V_0 side of O_r, never a reflex > 180 deg arc).
    let bisector = spec.bisector()?;
    if (mid_pt - spec.axis_origin).dot(bisector) >= 0.0 {
        return Ok(None);
    }

    // Room proof 1: both flanking straight edges leave v_start / v_end outward along walls
    // W1, W2 and have strictly more length than the base apex overhang `(R - r) tan(theta_0 / 2)`.
    let setback = spec.base_setback_from_tangent()?;
    if !(setback.is_finite() && setback >= 0.0) {
        return Ok(None);
    }
    // (#12127) a chamfer's flanks end on the seam to `P`, which stands `setback` past their
    // end sections on the base. `setback > 0` is an open bound (at 0 the corner is the arc's
    // own cone), so it is honoured less the fit margin (a thousand of the arc's edge
    // tolerances, §3.5 of the generic blend, as every open bound of the blend): within it the
    // chamfer is the arc's own, refused naming `r`, the largest size up to the one asked
    // that builds
    if chord && setback <= 1000.0 * edge::tolerance(target, e_m)? {
        return Ok(None);
    }
    let mut setbacks = [setback; 2];
    if let Some(offsets) = curved {
        let contacts = offsets.wall_contacts()?;
        for (side, (contact, vertex)) in contacts.into_iter().zip([v_start, v_end]).enumerate() {
            if !contact_in_face(k, target, if side == 0 { wf0 } else { wf1 }, contact, true)? {
                return Ok(None);
            }
            let start = vertex::point(target, vertex)?;
            let foot = contact - spec.base_normal * big_r;
            let demand = match offsets.round_wall(side) {
                None => start.distance(foot),
                Some(wall) => {
                    let a = start - wall.origin;
                    let b = foot - wall.origin;
                    wall.radius * det::atan2(a.cross(b).length(), a.dot(b))
                }
            };
            let Some(direction) =
                edge_tangent_leaving(k, target, if side == 0 { fe0 } else { fe1 }, vertex)?
            else {
                return Ok(None);
            };
            if !demand.is_finite() || demand <= EFF_ZERO || (foot - start).dot(direction) <= 0.0 {
                return Ok(None);
            }
            if let Some(slot) = setbacks.get_mut(side) {
                *slot = demand;
            }
        }
    }
    let [t0, t1] = spec.flanking_wall_tangents()?;
    for (side, (((e_i, len_i), v_i), t_i)) in [(fe0, flank_lengths[0]), (fe1, flank_lengths[1])]
        .into_iter()
        .zip([v_start, v_end])
        .zip([t0, t1])
        .enumerate()
    {
        if setbacks.get(side).copied().unwrap_or(f64::INFINITY) >= len_i - tol {
            return Ok(None);
        }
        let Some(dir) = edge_tangent_leaving(k, target, e_i, v_i)? else {
            return Ok(None);
        };
        if dir.dot(t_i) < 1.0 - 1.0e-3 {
            return Ok(None);
        }
    }

    // Room proof 2: both wall-cylinder seams follow the cylinder ruling into the part,
    // with room for their actual contact displacement (not R along the base normal).
    let [u0, u1] = spec.wall_rail_ends();
    let seam_direction = spec.height_direction().unitize()?;
    for ((((se_i, s_len), v_i), f_wall), u_i) in [(se0, seam_lengths[0]), (se1, seam_lengths[1])]
        .into_iter()
        .zip([v_start, v_end])
        .zip([wf0, wf1])
        .zip([u0, u1])
    {
        let v_pt = vertex::point(target, v_i)?;
        if u_i.distance(v_pt) >= s_len - tol {
            return Ok(None);
        }
        let Some(dir) = edge_tangent_leaving(k, target, se_i, v_i)? else {
            return Ok(None);
        };
        if dir.dot(seam_direction) < 1.0 - 1.0e-3 {
            return Ok(None);
        }
        if !contact_in_face(k, target, f_wall, u_i, false)? {
            return Ok(None);
        }
    }

    // Room proof 3: the floor apex `P` lies strictly inside the trimmed base face `f_base`,
    // and the top arc midpoint lies inside the trimmed corner cylinder `f_cyl`.
    if !contact_in_face(k, target, f_base, p_apex, true)? {
        return Ok(None);
    }
    let top_arc_mid = Surface::from(spec.patch()?).evaluate_point(k, Point2::new(0.5, 0.0))?;
    if !contact_in_face(k, target, f_cyl, top_arc_mid, false)? {
        return Ok(None);
    }

    Ok(Some(TightCornerBridge {
        spec,
        curved,
        setbacks,
        bridge_solver: bridge_solver_id,
        flank_solvers: [fs0, fs1],
        vertices: [v_start, v_end],
        flank_edges: [fe0, fe1],
        flank_edge_lengths: flank_lengths,
        base_face: f_base,
        cyl_face: f_cyl,
        wall_faces: [wf0, wf1],
        base_is_rail0,
        flank_base_is_rail0: flank_base_flags,
        tol,
        chord,
    }))
}

/// Session-level corner classification pass (called at the end of `create_corners`):
/// identifies every tight-corner bridge whose two endpoint vertices already classified as
/// [`BlendCornerEvent::Join`], proves single-corner and cross-bridge room (ensuring combined
/// setbacks on any shared flanking edge stay strictly below that edge's length), and upgrades
/// both endpoint corners to [`BlendCornerEvent::TightCornerJoin`].
///
/// # Errors
///
/// Cancellation, unported operations, or topology query failures.
pub fn classify_tight_corners<'s>(
    k: &Kernel,
    target: &mut Brep,
    live_solvers: &[(FilletSolverId, bool, &'s FilletSolver)],
    corners: &mut [FilletCorner],
) -> Result<()> {
    // Map each target vertex that currently holds an ordinary Join corner to its corner index.
    let mut join_corner_at: BTreeMap<VertexId, usize> = BTreeMap::new();
    for (idx, corner) in corners.iter().enumerate() {
        if corner
            .blend
            .is_some_and(|b| b.event == BlendCornerEvent::Join)
        {
            if let Some(v) = corner.filleted_vertex() {
                join_corner_at.insert(v, idx);
            }
        }
    }
    if join_corner_at.is_empty() {
        return Ok(());
    }

    // Build vertex -> live solvers adjacency for constant-circular incidence checks.
    let mut vertex_solvers: BTreeMap<VertexId, Vec<(FilletSolverId, bool, &'s FilletSolver)>> =
        BTreeMap::new();
    let mut candidates = Vec::new();
    for &(sid, is_const_circ, solver) in live_solvers {
        let Some(eu0) = solver.edgeuse(0)? else {
            continue;
        };
        let Some(edge_id) = eu1::edge(target, eu0)? else {
            continue;
        };
        let (sv, ev) = edge::start_end_vertices(target, edge_id)?;
        for v in [sv, ev].into_iter().flatten() {
            let entry = vertex_solvers.entry(v).or_default();
            if !entry.iter().any(|(existing, _, _)| *existing == sid) {
                entry.push((sid, is_const_circ, solver));
            }
        }
        if is_const_circ {
            if let (Some(v0), Some(v1)) = (sv, ev) {
                if join_corner_at.contains_key(&v0) && join_corner_at.contains_key(&v1) {
                    candidates.push((sid, solver));
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }

    let incident = |v: VertexId| -> Vec<(FilletSolverId, bool, &'s FilletSolver)> {
        vertex_solvers.get(&v).cloned().unwrap_or_default()
    };

    let mut found: Vec<TightCornerBridge> = Vec::new();
    for (sid, solver) in candidates {
        if let Some(bridge) = detect_bridge_for_solver(k, target, sid, solver, &incident)? {
            found.push(bridge);
        }
    }
    if found.is_empty() {
        return Ok(());
    }

    // Cross-bridge room proof: when two tight corners share a flanking straight edge, the sum
    // of their base-apex setbacks must stay strictly below that edge's length.
    let mut edge_demand: BTreeMap<EdgeId, (f64, f64, f64)> = BTreeMap::new();
    for bridge in &found {
        for ((&fe, &len), &setback) in bridge
            .flank_edges
            .iter()
            .zip(&bridge.flank_edge_lengths)
            .zip(&bridge.setbacks)
        {
            let entry = edge_demand.entry(fe).or_insert((0.0, len, bridge.tol));
            entry.0 += setback;
            entry.1 = entry.1.min(len);
            entry.2 = entry.2.max(bridge.tol);
        }
    }
    let overcrowded: BTreeSet<EdgeId> = edge_demand
        .into_iter()
        .filter_map(|(fe, (sum, len, tol))| (sum >= len - tol).then_some(fe))
        .collect();

    for bridge in found {
        if bridge.flank_edges.iter().any(|fe| overcrowded.contains(fe)) {
            continue;
        }
        let [v0, v1] = bridge.vertices;
        let (Some(&c0), Some(&c1)) = (join_corner_at.get(&v0), join_corner_at.get(&v1)) else {
            continue;
        };
        if c0 == c1 {
            continue;
        }
        let shared = Arc::new(bridge);
        for (side, corner_idx) in [(0_usize, c0), (1_usize, c1)] {
            if let Some(corner) = corners.get_mut(corner_idx) {
                corner.blend = Some(BlendCorner {
                    event: BlendCornerEvent::TightCornerJoin,
                    turn: BlendTurn::Mitre,
                    end: BlendEnd::OnEndFace,
                });
                corner.tight_corner = Some(TightCornerJoin {
                    bridge: Arc::clone(&shared),
                    side,
                });
            }
        }
    }
    Ok(())
}

/// Computes the exact parameter of `point` along `edge_id`'s curve (analytically along the
/// infinite line when linear, else via `drop_point`).
fn side_edge_param(k: &Kernel, target: &Brep, edge_id: EdgeId, point: Point3) -> Result<f64> {
    let curve = edge::curve(target, edge_id)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "side edge without curve"))?;
    let ivl = edge::interval(target, edge_id)?;
    let p_a = curve.evaluate_point(k, ivl.min())?;
    let p_b = curve.evaluate_point(k, ivl.max())?;
    let ab = p_b - p_a;
    let len2 = ab.dot(ab);
    if len2 > EFF_ZERO && curve.is_line(k, 10, 1e-6)?.is_some() {
        let frac = (point - p_a).dot(ab) / len2;
        return Ok(ivl.min() + (ivl.max() - ivl.min()) * frac);
    }
    let dropped = curve.drop_point(
        k,
        &ivl,
        point,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success {
        Ok(dropped.parameter)
    } else {
        Ok(ivl.min())
    }
}

/// Stage 8 hook: places the Join corner's wall vertex at `U_i = V_i + R n_F`, its floor vertex
/// at the exact floor apex `P`, and stores the orthogonal `V_i` section `TsectPnt` on the
/// flanking `R`-cylinder's vertex uses (so the cylinder surface spans all the way to `V_i`
/// while its floor rail trims at `P`).
///
/// Returns `Ok(true)` if the Join corner matched and was populated, `Ok(false)` to let the
/// standard vertex calculator run.
///
/// # Errors
///
/// Topology/geometry lookup errors or surface projection failures.
pub fn set_bridge_join_vertices(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    bridge: &TightCornerBridge,
    side: usize,
    bridge_solver: &FilletSolver,
    flank_solver: &FilletSolver,
) -> Result<bool> {
    let mut v_wall = None;
    let mut side_eu = None;
    let mut v_floor = None;
    for &fv in &corner.vertices {
        let rec = pseudo.fillet_vertex(fv)?;
        match (
            rec.fillet_vertex_type(),
            rec.point_classification().object(),
        ) {
            (FilletVertexType::RailXEdgeuse, Some(EntityRef::Edgeuse(eu))) => {
                v_wall = Some(fv);
                side_eu = Some(eu);
            }
            (FilletVertexType::Mate, Some(EntityRef::Face(face))) if face == bridge.base_face => {
                v_floor = Some(fv);
            }
            _ => {}
        }
    }
    let (Some(v_wall), Some(side_eu), Some(v_floor)) = (v_wall, side_eu, v_floor) else {
        return Ok(false);
    };

    let [u0, u1] = bridge.spec.wall_rail_ends();
    let [q0, q1] = bridge.spec.flanking_base_contacts();
    let [flank_floor0, flank_floor1] = bridge.flank_base_is_rail0;
    let (u_pt, q_floor, flank_base_is_rail0) = match side {
        0 => (u0, q0, flank_floor0),
        1 => (u1, q1, flank_floor1),
        _ => return Ok(false),
    };
    let p_apex = if let Some(offsets) = bridge.curved {
        offsets.join_at_offset(bridge.spec.round_radius)?
    } else {
        bridge.spec.base_apex()?
    };

    // 1. Wall vertex U_i on vertical tangent side edge.
    let side_edge = eu1::edge(target, side_eu)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "side edgeuse without edge"))?;
    let t_u = side_edge_param(k, target, side_edge, u_pt)?;
    pseudo.set_vertex_point(v_wall, u_pt)?;
    {
        let fv_mut = pseudo.fillet_vertex_mut(v_wall)?;
        fv_mut.set_original_t_param(t_u);
        fv_mut.set_status(FilStatus::Processed);
    }

    // 2. Floor vertex at exact floor apex P.
    let floor_surface = face2::surface(target, bridge.base_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "floor face without surface"))?;
    let uv_floor_p = drop_on_surface(k, floor_surface, p_apex)?.ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "floor apex did not project onto floor surface")
    })?;
    pseudo.set_vertex_point(v_floor, p_apex)?;
    {
        let fv_mut = pseudo.fillet_vertex_mut(v_floor)?;
        fv_mut.set_original_uv(uv_floor_p);
        fv_mut.set_status(FilStatus::Processed);
    }

    // 3. Orthogonal V_i section TsectPnt on flank_solver's vertex uses (so its cylinder spans
    //    fully to V_i / U_i while its floor rail trims at P).
    let flank_geom = flank_solver.first_fillet_geom()?;
    let flank_floor_rail = usize::from(!flank_base_is_rail0);
    let flank_wall_rail = 1 - flank_floor_rail;
    let flank_wall_base = flank_solver
        .surface(flank_wall_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "flank solver missing wall surface"))?
        .surface
        .base_surface();
    let flank_floor_base = flank_solver
        .surface(flank_floor_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "flank solver missing floor surface"))?
        .surface
        .base_surface();
    let uv_wall_u = drop_on_surface(k, flank_wall_base, u_pt)?.ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "wall rail end did not project onto wall surface")
    })?;
    let uv_floor_q = drop_on_surface(k, flank_floor_base, q_floor)?.ok_or_else(|| {
        SolidError::invalid_input(
            OP_BRIDGE,
            "flanking floor contact did not project onto floor surface",
        )
    })?;
    let mut flank_tsect = TsectPnt::new();
    let (f_first, f_second) = if flank_base_is_rail0 {
        (uv_floor_q, uv_wall_u)
    } else {
        (uv_wall_u, uv_floor_q)
    };
    *flank_tsect.uv_pos_mut(SrfIndex::First) = f_first;
    *flank_tsect.uv_pos_mut(SrfIndex::Second) = f_second;
    for v in [v_wall, v_floor] {
        if let Some(vu) = pseudo.vu_at_rail_end(v, Some(flank_geom), None, None)? {
            pseudo.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&flank_tsect);
        }
    }

    // 4. Clean TsectPnt on bridge_solver's vertex uses as well.
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let bridge_cyl_rail = usize::from(bridge.base_is_rail0);
    let bridge_cyl_base = bridge_solver
        .surface(bridge_cyl_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge solver missing cyl surface"))?
        .surface
        .base_surface();
    if let Some(uv_cyl_u) = drop_on_surface(k, bridge_cyl_base, u_pt)? {
        let mut bridge_tsect = TsectPnt::new();
        let (b_first, b_second) = if bridge.base_is_rail0 {
            (uv_floor_p, uv_cyl_u)
        } else {
            (uv_cyl_u, uv_floor_p)
        };
        *bridge_tsect.uv_pos_mut(SrfIndex::First) = b_first;
        *bridge_tsect.uv_pos_mut(SrfIndex::Second) = b_second;
        for v in [v_wall, v_floor] {
            if let Some(vu) = pseudo.vu_at_rail_end(v, Some(bridge_geom), None, None)? {
                pseudo
                    .fillet_vertexuse_mut(vu)?
                    .set_tsect_pnt(&bridge_tsect);
            }
        }
    }

    Ok(true)
}

/// Determines whether `bridge_solver`'s cylinder rail in `pseudo` runs from `vertices[1]` to
/// `vertices[0]` (so `u = 0` on the tight-corner patch aligns with the rail's start vertex).
fn bridge_u_reversed(
    pseudo: &FilletBrep,
    bridge: &TightCornerBridge,
    bridge_solver: &FilletSolver,
) -> Result<bool> {
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let cyl_rail = usize::from(bridge.base_is_rail0);
    let rail_edge = pseudo
        .geom(bridge_geom)?
        .rail(cyl_rail)
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge geometry missing cyl rail"))?;
    let prim = eu1::primary_edgeuse(pseudo.brep(), rail_edge)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge rail missing primary eu"))?;
    let vu0 =
        pseudo.brep().edgeuse(prim)?.vertexuse.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "bridge rail eu missing vertexuse")
        })?;
    let v0 = crate::topology::vertexuse::vertex(pseudo.brep(), vu0)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge rail vu missing vertex"))?;
    let p0 = pseudo.vertex_point(v0)?;
    let [u0, u1] = bridge.spec.wall_rail_ends();
    Ok(p0.distance(u1) < p0.distance(u0))
}

/// Corner-kind Stage 8 dispatch for [`BlendCornerEvent::TightCornerJoin`]: places the corner's
/// wall vertex at `U_i = V_i + R n_F`, its base vertex at the exact sharp-corner apex `P`, and
/// stores the orthogonal `V_i` section `TsectPnt` on the flanking `R`-cylinder's vertex uses.
///
/// # Errors
///
/// Missing corner state, missing live solvers, or topology/geometry lookup failures.
pub fn place_tight_corner_vertices(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &impl BallSolvers,
) -> Result<()> {
    let tc = corner.tight_corner.as_ref().ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "tight-corner join missing bridge state")
    })?;
    let bridge = &tc.bridge;
    let side = tc.side;
    let [flank0, flank1] = bridge.flank_solvers;
    let flank_id = if side == 0 { flank0 } else { flank1 };
    let bridge_solver = solvers.solver(bridge.bridge_solver)?;
    let flank_solver = solvers.solver(flank_id)?;
    if !set_bridge_join_vertices(
        k,
        target,
        pseudo,
        corner,
        bridge,
        side,
        bridge_solver,
        flank_solver,
    )? {
        return Err(SolidError::invalid_input(
            OP_BRIDGE,
            "tight-corner join topology did not match expected wall and base vertices",
        ));
    }
    Ok(())
}

/// Stage 10 hook: builds the corner's [`FilletGeomParts`] directly from the four actual target
/// support faces (`base`, `cylinder`, `walls`) and stores them into `bridge_solver`'s first
/// fillet geometry. A round's corner is the ball's own surface
/// ([`TightCornerSpec::ball_patch_from_points`]), carrying
/// [`crate::surface::procedural_blend::corner::CornerDefinition::TightCorner`] (bound `0`); a
/// cylindrical-wall fan is rational degree `(2, 10)`, with the same corner definition. A
/// chamfer's (`bridge.chord`, #12127) is the exact rational degree-`(2, 1)` cone of
/// [`TightCornerSpec::build_chord_geom_parts`], which carries no procedural definition.
///
/// # Errors
///
/// Those of geometry lookup, support derivation, patch construction, and [`store_parts`].
pub fn build_bridge_solver_geom(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    bridge: &TightCornerBridge,
    bridge_solver: &FilletSolver,
) -> Result<()> {
    let u_reversed = bridge_u_reversed(pseudo, bridge, bridge_solver)?;
    let oriented = bridge.oriented_spec(u_reversed);
    let [wf0, wf1] = bridge.oriented_wall_faces(u_reversed);
    let base_surf = face2::surface(target, bridge.base_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "base face without surface"))?;
    let cyl_surf = face2::surface(target, bridge.cyl_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "cylinder face without surface"))?;
    let w0_surf = face2::surface(target, wf0)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "wall 0 face without surface"))?;
    let w1_surf = face2::surface(target, wf1)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "wall 1 face without surface"))?;

    let parts = if let Some(offsets) = bridge.curved {
        let offsets = if u_reversed {
            offsets.reversed_walls()
        } else {
            offsets
        };
        offsets.build_smooth_geom_parts(
            k,
            base_surf,
            cyl_surf,
            [w0_surf, w1_surf],
            bridge.base_is_rail0,
            bridge.tol,
        )?
    } else if bridge.chord {
        oriented.build_chord_geom_parts(
            k,
            base_surf,
            cyl_surf,
            [w0_surf, w1_surf],
            bridge.base_is_rail0,
            bridge.tol,
        )?
    } else {
        oriented.build_fillet_geom_parts(
            k,
            base_surf,
            cyl_surf,
            [w0_surf, w1_surf],
            bridge.base_is_rail0,
            bridge.tol,
        )?
    };
    store_parts(bridge_solver, pseudo, None, parts)
}

/// Corner-kind Stage 15 dispatch for [`BlendCornerEvent::TightCornerJoin`]: sets the exact 3D
/// seam curve and exact 2D UV trim curves on the Join corner's `CrossSection` edge, and marks
/// it `Precomputed` ([`build_bridge_join_edge`]).
///
/// # Errors
///
/// Missing corner state, missing live solvers, or exact curve / UV lift failures.
pub fn tight_corner_edge_geom(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &impl BallSolvers,
) -> Result<()> {
    let tc = corner.tight_corner.as_ref().ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "tight-corner join missing bridge state")
    })?;
    let bridge = &tc.bridge;
    let side = tc.side;
    let [flank0, flank1] = bridge.flank_solvers;
    let flank_id = if side == 0 { flank0 } else { flank1 };
    let bridge_solver = solvers.solver(bridge.bridge_solver)?;
    let flank_solver = solvers.solver(flank_id)?;
    if !build_bridge_join_edge(k, pseudo, corner, bridge, side, bridge_solver, flank_solver)? {
        return Err(SolidError::invalid_input(
            OP_BRIDGE,
            "tight-corner join missing cross-section seam edge",
        ));
    }
    Ok(())
}

/// Stage 15 helper: sets the exact 3D seam curve and exact 2D UV trim curves on the Join
/// corner's `CrossSection` edge, and marks it `Precomputed`. For a round: the rational
/// quadratic elliptical seam, a linear iso-`u` trim on the tight-corner patch and a rational
/// cubic on the flanking `R`-cylinder. A cylindrical-wall fan takes its rational
/// sides from its own net and certifies their full lifted images on both flanks.
/// For a chamfer (`bridge.chord`, #12127): the straight
/// seam `U_i -> P`, a linear iso-`u` trim on the cone and a straight UV line on the flanking
/// chamfer's plane ([`TightCornerSpec::line_seam_uv_curve`]).
///
/// # Errors
///
/// Those of topology/surface lookup, exact curve construction, or UV lifting failure.
pub fn build_bridge_join_edge(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    bridge: &TightCornerBridge,
    side: usize,
    bridge_solver: &FilletSolver,
    flank_solver: &FilletSolver,
) -> Result<bool> {
    let u_reversed = bridge_u_reversed(pseudo, bridge, bridge_solver)?;
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let flank_geom = flank_solver.first_fillet_geom()?;

    let mut handled = false;
    for &section in &corner.edges {
        if pseudo.fillet_edge(section)?.fillet_edge_type() != FilletEdgeType::CrossSection
            || pseudo.brep().edge(section)?.curve.is_some()
        {
            continue;
        }
        let start = edge::vertex(pseudo.brep(), section)?
            .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "join section missing start"))?;
        let from_wall_to_floor =
            pseudo.fillet_vertex(start)?.fillet_vertex_type() == FilletVertexType::RailXEdgeuse;

        let prim = eu1::primary_edgeuse(pseudo.brep(), section)?.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "join section missing primary edgeuse")
        })?;
        let mate = eu1::mate(pseudo.brep(), prim)?.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "join section missing mate edgeuse")
        })?;
        let g_prim = pseudo.fillet_edgeuse(prim)?.fillet_geom();
        let g_mate = pseudo.fillet_edgeuse(mate)?.fillet_geom();
        let (eu_bridge, eu_flank) = if g_prim == Some(bridge_geom) && g_mate == Some(flank_geom) {
            (prim, mate)
        } else if g_prim == Some(flank_geom) && g_mate == Some(bridge_geom) {
            (mate, prim)
        } else {
            continue;
        };

        let curve_3d = Curve::from(if let Some(offsets) = bridge.curved {
            offsets.seam_curve(side, from_wall_to_floor)?
        } else if bridge.chord {
            bridge.spec.chord_seam_curve(side, from_wall_to_floor)?
        } else {
            bridge.spec.seam_curve(side, from_wall_to_floor)?
        });
        let patch_side = if u_reversed { 1 - side } else { side };
        let oriented = bridge.oriented_spec(u_reversed);
        // the iso-u line of the patch: the chord patch is linear in v too, so it holds the
        // straight seam pointwise as the round's patch holds its conic
        let uv_bridge = Curve::from(oriented.patch_seam_uv_curve(
            patch_side,
            bridge.base_is_rail0,
            from_wall_to_floor,
        )?);
        let mut flank_surface = pseudo
            .geom(flank_geom)?
            .fillet_surface(None)?
            .ok_or_else(|| {
                SolidError::invalid_input(OP_BRIDGE, "flanking solver missing fillet surface")
            })?
            .clone();
        let flank_domain = flank_surface.natural_uv_domain_with_nurb(k)?;
        let uv_flank = if bridge.curved.is_some() {
            let patch = pseudo
                .geom(bridge_geom)?
                .fillet_surface(None)?
                .ok_or_else(|| {
                    SolidError::invalid_input(OP_BRIDGE, "smooth corner surface missing")
                })?;
            if proved_trim_gap(
                k,
                patch,
                &uv_bridge,
                &curve_3d,
                curve_3d.natural_interval(),
                bridge.tol,
            )?
            .is_none()
            {
                return Err(SolidError::invalid_input(
                    OP_BRIDGE,
                    "smooth corner seam has no certified patch trim",
                ));
            }
            lifted_trim(k, &flank_surface, &curve_3d, bridge.tol)?.ok_or_else(|| {
                SolidError::invalid_input(
                    OP_BRIDGE,
                    "smooth corner seam has no certified flank trim",
                )
            })?
        } else if bridge.chord {
            Curve::from(
                TightCornerSpec::line_seam_uv_curve(k, &flank_surface, &curve_3d, bridge.tol)?
                    .ok_or_else(|| {
                        SolidError::invalid_input(
                            OP_BRIDGE,
                            "failed to lift the straight seam's UV line onto the flanking chamfer",
                        )
                    })?,
            )
        } else {
            Curve::from(
                TightCornerSpec::cylinder_seam_uv_curve(
                    k,
                    &mut flank_surface,
                    &curve_3d,
                    bridge.tol,
                )?
                .ok_or_else(|| {
                    SolidError::invalid_input(
                        OP_BRIDGE,
                        "failed to lift exact rational cubic seam UV curve onto flanking cylinder",
                    )
                })?,
            )
        };

        if flank_surface.natural_uv_domain_with_nurb(k)? != flank_domain {
            // The same cylinder with a longer domain: it keeps the class it was built with.
            let flank = pseudo.geom_mut(flank_geom)?;
            let exact_class = flank.exact_class;
            flank.set_fillet_surface(Some(flank_surface));
            flank.exact_class = exact_class;
        }

        set_edge_curve(pseudo.brep_mut(), section, Some(curve_3d))?;
        pseudo.set_edgeuse_uv_curve(eu_bridge, Some(uv_bridge), true, true)?;
        pseudo
            .geom_mut(bridge_geom)?
            .add_side_fillet_edgeuse(eu_bridge);
        pseudo.set_edgeuse_uv_curve(eu_flank, Some(uv_flank), true, true)?;
        pseudo
            .geom_mut(flank_geom)?
            .add_side_fillet_edgeuse(eu_flank);
        pseudo
            .fillet_edge_mut(section)?
            .set_fillet_edge_type(FilletEdgeType::Precomputed);
        handled = true;
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::surface::surf_of_revolution::SurfOfRevolution;
    use core::f64::consts::PI;

    /// Inclining the R5 cylinder changes its base circle to an ellipse, not its radius.
    /// Inward wall normals `(c,0,-s)`, `(0,c,-s)` and base normal `-Z` give the
    /// ruling `(t,t,1)` and top-axis point `(30t+5/c,30t+5/c,30)`.
    /// The R6 flanks' centres are at z=24 and y (or x) `q=24t+6/c`.
    /// Each seam must stay exactly on that R6 cylinder and meet its ruling tangentially.
    /// The old specification refuses the first nonzero draft, before constructing a patch.
    #[test]
    fn inclined_tight_corner_seams_are_exact_and_g1_after_swapping_or_mirroring() {
        let k = Kernel::default();
        for (degrees, other_degrees) in [(2.0_f64, 2.0_f64), (-2.0, -2.0), (0.5, 0.5), (2.0, 3.0)] {
            let a = degrees.to_radians();
            let b = other_degrees.to_radians();
            let n0 = Vec3::new(det::cos(a), 0.0, -det::sin(a));
            let n1 = Vec3::new(0.0, det::cos(b), -det::sin(b));
            let origin = Point3::new(
                30.0 * det::tan(a) + 5.0 / det::cos(a),
                30.0 * det::tan(b) + 5.0 / det::cos(b),
                30.0,
            );
            for mirror in [1.0, -1.0] {
                let reflect = |p: Point3| Point3::new(mirror * p.x, p.y, p.z);
                for walls in [[n0, n1], [n1, n0]] {
                    let spec = TightCornerSpec::new(
                        reflect(origin),
                        Vec3::new(0.0, 0.0, -1.0),
                        walls.map(reflect),
                        5.0,
                        6.0,
                    )
                    .unwrap();
                    assert_eq!(spec.from_stored().unwrap(), spec);
                    let patch = Surface::from(spec.patch().unwrap());
                    let axis = spec.wall_normals[0]
                        .cross(spec.wall_normals[1])
                        .unitize()
                        .unwrap();
                    let apex = spec.base_apex().unwrap();
                    for (side, normal) in spec.wall_normals.into_iter().enumerate() {
                        let u = if side == 0 { 0.0 } else { 1.0 };
                        let ruling = normal.cross(spec.base_normal).unitize().unwrap();
                        // At P, the circle centre is P + R*n_F; displacement along the
                        // ruling does not affect distance to the flanking cylinder's axis.
                        let centre = apex + spec.base_normal * 6.0;
                        let seam = Curve::from(spec.seam_curve(side, true).unwrap());
                        for j in 0..=16 {
                            let v = f64::from(j) / 16.0;
                            let e = patch
                                .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                                .unwrap();
                            let radial = e[0][0] - centre;
                            let radial = radial - ruling * radial.dot(ruling);
                            assert!(
                                (radial.length() - 6.0).abs() < 1e-10,
                                "{degrees}, {other_degrees}, {side}, {v}"
                            );
                            assert!(e[0][0].distance(seam.evaluate_point(&k, v).unwrap()) < 1e-10);
                            if j < 16 {
                                assert!(
                                    e[1][0]
                                        .unitize()
                                        .unwrap()
                                        .dot(radial.unitize().unwrap())
                                        .abs()
                                        < 1e-10
                                );
                            }
                        }
                    }
                    for j in 0..=16 {
                        let u = f64::from(j) / 16.0;
                        let e = patch
                            .evaluate(&k, Point2::new(u, 0.0), 1, 1, EvaluateFlags::default())
                            .unwrap();
                        let radial = e[0][0] - spec.axis_origin;
                        let radial = radial - axis * radial.dot(axis);
                        assert!((radial.length() - 5.0).abs() < 1e-10);
                        assert!(e[0][1].unitize().unwrap().cross(axis).length() < 1e-10);
                        let e = patch
                            .evaluate(&k, Point2::new(u, 1.0), 1, 1, EvaluateFlags::default())
                            .unwrap();
                        assert!(e[0][0].distance(apex) < 1e-10);
                        assert!(e[0][1].dot(spec.base_normal).abs() < 1e-10);
                    }
                }
            }
        }
    }

    fn make_spec_angle(theta_0: f64, r: f64, big_r: f64) -> TightCornerSpec {
        // Bisector along (-1, -1, 0) / sqrt(2) -> rotate by +/- theta_0/2 around +z.
        let half = 0.5 * theta_0;
        let n0 = Vec3::new(-det::cos(half), -det::sin(half), 0.0);
        let n1 = Vec3::new(-det::cos(half), det::sin(half), 0.0);
        TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [n0, n1],
            r,
            big_r,
        )
        .unwrap()
    }

    /// The supplied block, built from the exact four support surfaces. No triangle
    /// mesh or tangent-plane replacement participates in the offset construction.
    fn hollow_corner_supports(k: &Kernel, r: f64) -> ([Surface; 4], Point3, [Vec3; 2]) {
        let o = Point3::new(r, 55.0 - (225.0 + 90.0 * r).sqrt(), 0.0);
        let c = Point3::new(20.0, 55.0, 0.0);
        cylindrical_corner_supports(k, r, o, c, 25.0)
    }

    fn cylindrical_corner_supports(
        k: &Kernel,
        r: f64,
        o: Point3,
        c: Point3,
        wall_radius: f64,
    ) -> ([Surface; 4], Point3, [Vec3; 2]) {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;

        let normals = [Vec3::new(1.0, 0.0, 0.0), (o - c).unitize().unwrap()];
        let dom = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
        let base = Surface::from(Plane::new(
            Point3::default(),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let plane = Surface::from(Plane::new(
            Point3::default(),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let cylinder = |origin, radius| {
            let frame = Axis2Placement::from_stored(
                origin,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            );
            Surface::from(
                Cone::create_canonical(k, &frame, radius, radius, 10.0, false, false).unwrap(),
            )
        };
        (
            [base, cylinder(o, r), plane, cylinder(c, wall_radius)],
            o,
            normals,
        )
    }

    #[test]
    fn hollow_wall_smooth_fan_keeps_real_contacts_and_rebuilds() {
        use crate::blend::blend_corner::tight_spec::TightCornerSupports;
        let k = Kernel::default();
        for (r, big_r) in [(3.0, 3.1), (3.0, 4.0), (3.0, 6.0), (1.0, 2.0), (1.0, 4.0)] {
            let ([base, cylinder, plane, hollow], o, hints) = hollow_corner_supports(&k, r);
            for reversed in [false, true] {
                let (walls, normals) = if reversed {
                    ([&hollow, &plane], [hints[1], hints[0]])
                } else {
                    ([&plane, &hollow], hints)
                };
                let nf = Vec3::new(0.0, 0.0, 1.0);
                let geometry = TightCornerSpec::derive_support_geometry(
                    &k, &base, &cylinder, walls, big_r, nf, normals, 1e-6,
                )
                .unwrap();
                let TightCornerSupports::Cylindrical(offsets) = geometry else {
                    panic!("a hollow wall must not be treated as its tangent plane");
                };
                // x=R, |P-(20,55)|=25+R gives y=55-sqrt(225+90R).
                // In particular, R=4 gives 30.8132267551, not the tangent-plane
                // construction's 30.7288049513 (an error far above any tolerance).
                let p = Point3::new(big_r, 55.0 - (225.0 + 90.0 * big_r).sqrt(), 0.0);
                let center = offsets.ball_center().unwrap();
                assert!(center.distance(p + nf * big_r) < 1e-11);
                assert!(offsets.join_at_offset(r).unwrap().distance(o) < 1e-11);
                let mut feet = offsets.wall_contacts().unwrap();
                if reversed {
                    feet.swap(0, 1);
                }
                assert!(feet[0].x.abs() < 1e-11);
                let c = Point3::new(20.0, 55.0, big_r);
                assert!(((feet[1] - c).length() - 25.0).abs() < 1e-11);
                for foot in feet {
                    assert!((center.distance(foot) - big_r).abs() < 1e-11);
                }
                check_smooth_corner(&k, &offsets, [&base, &cylinder, walls[0], walls[1]]);
                assert!(offsets.join_at_offset(f64::NAN).is_err());
                assert!(offsets.join_at_offset(-1.0).is_err());
                assert!(offsets.join_at_offset(big_r + 1.0).is_err());
                assert!(offsets.seam_curve(2, true).is_err());
            }
        }
    }

    #[test]
    fn hollow_wall_smooth_fan_turns_translates_and_scales_with_supports() {
        use crate::blend::blend_corner::tight_spec::TightCornerSupports;
        use crate::geom::axis2_placement::Axis2Placement;
        let k = Kernel::default();
        let (mut supports, _, hints) = hollow_corner_supports(&k, 3.0);
        let nf = Vec3::new(0.0, 0.0, 1.0);
        let [base, tip, plane, hollow] = &supports;
        let geometry = TightCornerSpec::derive_support_geometry(
            &k,
            base,
            tip,
            [plane, hollow],
            4.0,
            nf,
            hints,
            1e-6,
        )
        .unwrap();
        let TightCornerSupports::Cylindrical(original) = geometry else {
            panic!("expected cylindrical-wall offsets")
        };
        let original = Surface::from(original.smooth_patch(false).unwrap());
        let mut placement = Axis2Placement::default();
        placement
            .set_canonical(
                Point3::new(15.0, -7.0, 3.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            )
            .unwrap();
        for surface in &mut supports {
            surface
                .transform(&k, &placement, Some(Vec3::new(2.0, 2.0, 2.0)))
                .unwrap();
        }
        // Placement sends (x,y,z) to (z,x,y); all directions must follow it.
        let turn = |p: Point3| Point3::new(p.z, p.x, p.y);
        let [base, cylinder, plane, hollow] = supports;
        let TightCornerSupports::Cylindrical(offsets) = TightCornerSpec::derive_support_geometry(
            &k,
            &base,
            &cylinder,
            [&plane, &hollow],
            8.0,
            turn(nf),
            [turn(hints[0]), turn(hints[1])],
            1e-6,
        )
        .unwrap() else {
            panic!("expected cylindrical offsets")
        };
        let center = Point3::new(4.0, 55.0 - 585.0_f64.sqrt(), 4.0);
        let moved = turn(center) * 2.0 + Vec3::new(15.0, -7.0, 3.0);
        assert!(offsets.ball_center().unwrap().distance(moved) < 1e-10);
        let surface = offsets
            .build_smooth_geom_parts(&k, &base, &cylinder, [&plane, &hollow], false, 1e-6)
            .unwrap()
            .surface;
        assert_eq!(
            surface.procedural_blend().unwrap().recertify(&k).unwrap(),
            0.0
        );
        for iu in 0..=8 {
            for iv in 0..=8 {
                let uv = Point2::new(f64::from(iu) / 8.0, f64::from(iv) / 8.0);
                let expected = turn(original.evaluate_point(&k, uv).unwrap()) * 2.0
                    + Vec3::new(15.0, -7.0, 3.0);
                assert!(surface.evaluate_point(&k, uv).unwrap().distance(expected) < 1e-9);
            }
        }
    }

    fn check_smooth_corner(
        k: &Kernel,
        offsets: &CylindricalCornerOffsets,
        supports: [&Surface; 4],
    ) {
        use crate::surface::procedural_blend::convert::{corner_rebuild, corner_to_record};
        use crate::surface::procedural_blend::record::CornerRecord;
        let [base, tip, w0, w1] = supports;
        let frame = offsets.frame();
        let big_r = frame.round_radius;
        let [n0, n1] = frame.wall_normals;
        let flags = EvaluateFlags {
            non_zero_tangents: false,
            ..EvaluateFlags::default()
        };
        for base_is_rail0 in [false, true] {
            let surface = offsets
                .build_smooth_geom_parts(k, base, tip, [w0, w1], base_is_rail0, 1e-6)
                .unwrap()
                .surface;
            assert_eq!(
                surface.procedural_blend().unwrap().recertify(k).unwrap(),
                0.0
            );
            let record = corner_to_record(k, &surface).unwrap();
            let json = serde_json::to_string(&record).unwrap();
            let rebuilt = corner_rebuild(k, &serde_json::from_str(&json).unwrap()).unwrap();
            assert_eq!(corner_to_record(k, &rebuilt).unwrap(), record);
            let CornerRecord::TightCorner(mut changed) = record else {
                panic!("expected the retained tight-corner record")
            };
            changed.net.points[0][0] += 0.01;
            assert!(corner_rebuild(k, &CornerRecord::TightCorner(changed)).is_err());
            for side in 0..2 {
                let u = f64::from(u8::try_from(side).unwrap());
                let seam = offsets.seam_curve(side, true).unwrap();
                let reversed = offsets.seam_curve(side, false).unwrap();
                for step in 0..=20 {
                    let v = f64::from(step) / 20.0;
                    let pv = if base_is_rail0 { 1.0 - v } else { v };
                    let jet = surface
                        .evaluate(k, Point2::new(u, pv), 1, 1, flags)
                        .unwrap();
                    let point = jet[0][0];
                    assert!(point.distance(seam.evaluate_point(v).unwrap()) < 1e-10);
                    assert!(point.distance(reversed.evaluate_point(1.0 - v).unwrap()) < 1e-10);
                    let den =
                        (1.0 - v) * (1.0 - v) + std::f64::consts::SQRT_2 * v * (1.0 - v) + v * v;
                    let gamma = v * v / den;
                    let alpha = (1.0 - v) * (1.0 - v) / den;
                    assert!((point.z - big_r * alpha).abs() < 1e-10);
                    let normal = if let Some(wall) = offsets.round_wall(side) {
                        let radial = point - frame.base_normal * point.z - wall.origin;
                        let expected = wall.offset_radius(big_r * gamma);
                        assert!((radial.length() - expected).abs() < 1e-10);
                        radial.unitize().unwrap() * wall.side
                    } else {
                        assert!((point.x - big_r * gamma).abs() < 1e-10);
                        Vec3::new(1.0, 0.0, 0.0)
                    };
                    if step < 20 {
                        // The exact flank normals are ((q-R)n+(h-R)nF)/R.
                        // Agreement rules out a crease between round faces.
                        let expected = (normal * (gamma - 1.0) + frame.base_normal * (alpha - 1.0))
                            .unitize()
                            .unwrap();
                        let mut actual = jet[1][0].cross(jet[0][1]).unitize().unwrap();
                        if (n0.cross(n1).dot(frame.base_normal) > 0.0) ^ base_is_rail0 {
                            actual = -actual;
                        }
                        assert!(
                            (actual - expected).length() < 1e-9,
                            "R={big_r} side={side} v={v} rail0={base_is_rail0}"
                        );
                    }
                }
            }
            for step in 0..=10 {
                let u = f64::from(step) / 10.0;
                let top_v = if base_is_rail0 { 1.0 } else { 0.0 };
                let top = surface
                    .evaluate(k, Point2::new(u, top_v), 1, 1, flags)
                    .unwrap();
                let radial = top[0][0] - frame.axis_origin - frame.base_normal * big_r;
                assert!((radial.length() - frame.corner_radius).abs() < 1e-10);
                assert!(
                    top[0][1]
                        .unitize()
                        .unwrap()
                        .cross(frame.base_normal)
                        .length()
                        < 1e-9
                );
                let normal = top[1][0].cross(top[0][1]).unitize().unwrap();
                assert!(normal.cross(radial.unitize().unwrap()).length() < 1e-9);
                let floor = surface
                    .evaluate(k, Point2::new(u, 1.0 - top_v), 1, 1, flags)
                    .unwrap();
                assert!(floor[0][0].distance(offsets.join_at_offset(big_r).unwrap()) < 1e-10);
                assert!(floor[1][0].length() < 1e-10);
                assert!(floor[0][1].unitize().unwrap().dot(frame.base_normal).abs() < 1e-9);
                // Su vanishes at P; Suv is its first nonzero term and gives the limit.
                let normal = floor[1][1].cross(floor[0][1]).unitize().unwrap();
                assert!(normal.cross(frame.base_normal).length() < 1e-9);
            }
            let mut sign = None;
            for iu in 1..10 {
                for iv in 1..10 {
                    let uv = Point2::new(f64::from(iu) / 10.0, f64::from(iv) / 10.0);
                    let jet = surface.evaluate(k, uv, 1, 1, flags).unwrap();
                    let normal = jet[1][0].cross(jet[0][1]);
                    assert!(normal.length() > 1e-8);
                    assert_ne!(normal.z, 0.0);
                    if let Some(previous) = sign {
                        assert_eq!(normal.z.signum(), previous);
                    } else {
                        sign = Some(normal.z.signum());
                    }
                }
            }
        }
    }

    /// #20175: two round walls, each given by its axis in the base, its radius and the ball's
    /// side of it, with the axis of an upright round of radius `r` between them.
    fn round_corner_supports(
        k: &Kernel,
        r: f64,
        walls: [(f64, f64, f64, f64); 2],
    ) -> ([Surface; 4], [Vec3; 2], Point3) {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;

        // The tip's axis: |O-C1| = B1+s1*r and |O-C2| = B2+s2*r, above the line C1 C2.
        let [c1, c2] = walls.map(|(x, y, _, _)| Point3::new(x, y, 0.0));
        let [a, b] = walls.map(|(_, _, radius, side)| radius + side * r);
        let apart = c2 - c1;
        let along = (apart.dot(apart) + a * a - b * b) / (2.0 * apart.length());
        let up = Vec3::new(-apart.y, apart.x, 0.0).unitize().unwrap();
        let o = c1 + apart.unitize().unwrap() * along + up * (a * a - along * along).sqrt();
        let base = Surface::from(Plane::new(
            Point3::default(),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
        ));
        let cylinder = |origin, radius| {
            let frame = Axis2Placement::from_stored(
                origin,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            );
            Surface::from(
                Cone::create_canonical(k, &frame, radius, radius, 20.0, false, false).unwrap(),
            )
        };
        let hints = [
            (o - c1).unitize().unwrap() * walls[0].3,
            (o - c2).unitize().unwrap() * walls[1].3,
        ];
        (
            [
                base,
                cylinder(o, r),
                cylinder(c1, walls[0].2),
                cylinder(c2, walls[1].2),
            ],
            hints,
            o,
        )
    }

    #[test]
    fn a_corner_between_two_round_walls_is_smooth_on_both() {
        let k = Kernel::default();
        let nf = Vec3::new(0.0, 0.0, 1.0);
        for (name, walls) in [
            (
                "two bosses",
                [(-10.0, 0.0, 20.0, 1.0), (12.0, 0.0, 18.0, 1.0)],
            ),
            (
                "equal bosses",
                [(-15.0, 0.0, 20.0, 1.0), (15.0, 0.0, 20.0, 1.0)],
            ),
            (
                "a slight kink",
                [(0.0, 0.0, 20.0, 1.0), (8.0, 0.0, 12.02, 1.0)],
            ),
            (
                "two hollows",
                [(-10.0, 0.0, 40.0, -1.0), (10.0, 0.0, 36.0, -1.0)],
            ),
            (
                "a boss in a bore",
                [(0.0, 0.0, 40.0, -1.0), (35.0, 0.0, 10.0, 1.0)],
            ),
        ] {
            for (r, big_r) in [(2.0, 2.1), (2.0, 5.0), (2.0, 8.0), (0.5, 3.0)] {
                let ([base, tip, w0, w1], hints, o) = round_corner_supports(&k, r, walls);
                for reversed in [false, true] {
                    let (pair, normals) = if reversed {
                        ([&w1, &w0], [hints[1], hints[0]])
                    } else {
                        ([&w0, &w1], hints)
                    };
                    let geometry = TightCornerSpec::derive_support_geometry(
                        &k, &base, &tip, pair, big_r, nf, normals, 1e-6,
                    )
                    .unwrap_or_else(|e| panic!("{name}, r={r}, R={big_r}: {e:?}"));
                    let TightCornerSupports::Cylindrical(offsets) = geometry else {
                        panic!("{name}: a round wall must not be taken as its tangent plane");
                    };
                    assert!(offsets.join_at_offset(r).unwrap().distance(o) < 1e-9);
                    // The ball touches both walls: its centre is R from each of them.
                    let center = offsets.ball_center().unwrap();
                    for ((x, y, radius, side), foot) in if reversed {
                        [walls[1], walls[0]]
                    } else {
                        walls
                    }
                    .into_iter()
                    .zip(offsets.wall_contacts().unwrap())
                    {
                        let axis = Point3::new(x, y, big_r);
                        assert!(((center - axis).length() - (radius + side * big_r)).abs() < 1e-9);
                        assert!(((foot - axis).length() - radius).abs() < 1e-9);
                        assert!((center.distance(foot) - big_r).abs() < 1e-9);
                    }
                    offsets
                        .smooth_patch(false)
                        .unwrap_or_else(|e| panic!("{name}, r={r}, R={big_r}: {e:?}"));
                    check_smooth_corner(&k, &offsets, [&base, &tip, pair[0], pair[1]]);
                }
            }
        }
    }

    #[test]
    fn large_cylinder_smooth_fan_converges_to_the_existing_planar_fan() {
        use crate::blend::blend_corner::tight_spec::TightCornerSupports;
        let k = Kernel::default();
        let radius = 1_000_000.0;
        let r = 3.0;
        let o = Point3::new(r, 30.0 - r, 0.0);
        let c = Point3::new(r, radius + 30.0, 0.0);
        let ([base, tip, plane, hollow], _, normals) =
            cylindrical_corner_supports(&k, r, o, c, radius);
        let nf = Vec3::new(0.0, 0.0, 1.0);
        let flags = EvaluateFlags {
            non_zero_tangents: false,
            ..EvaluateFlags::default()
        };
        for big_r in [4.0, 6.0] {
            let geometry = TightCornerSpec::derive_support_geometry(
                &k,
                &base,
                &tip,
                [&plane, &hollow],
                big_r,
                nf,
                normals,
                1e-6,
            )
            .unwrap();
            let TightCornerSupports::Cylindrical(offsets) = geometry else {
                panic!("expected cylindrical-wall offsets")
            };
            let curved = Surface::from(offsets.smooth_patch(false).unwrap());
            let planar = Surface::from(
                TightCornerSpec::new(o, nf, normals, r, big_r)
                    .unwrap()
                    .patch()
                    .unwrap(),
            );
            let delta = big_r - r;
            // b=B+r, e=d-r, e0=delta*gamma. The weighted angular law gives
            // 0<=e0-e<=3delta²/(8b). The circle/line offset contributes
            // eta=e²/(b+e+sqrt(b²+2be))<=delta²/(2b), hence |M-M0|<=delta²/b.
            // Radius error is <=3delta²/(8b); radial-normal displacement contributes
            // <=r*delta/(2b). This slightly larger bound encloses their sum.
            let bound = delta * (3.0 * delta + r) / (2.0 * (radius + r));
            let normal_bound = delta / (2.0 * (radius + r));
            let cosine = std::f64::consts::FRAC_1_SQRT_2;
            for iu in 0..=20 {
                let u = f64::from(iu) / 20.0;
                // Convert stereographic u to the old rational quadratic parameter.
                let old_u = u / (cosine + (1.0 - cosine) * u);
                for iv in 0..=20 {
                    let v = f64::from(iv) / 20.0;
                    let actual = curved.evaluate_point(&k, Point2::new(u, v)).unwrap();
                    let expected = planar.evaluate_point(&k, Point2::new(old_u, v)).unwrap();
                    assert!(
                        actual.distance(expected) <= bound,
                        "R={big_r} u={u} v={v}: distance={}",
                        actual.distance(expected)
                    );
                    if (iu == 0 || iu == 20) && iv < 20 {
                        let a = curved.evaluate(&k, Point2::new(u, v), 1, 1, flags).unwrap();
                        let b = planar
                            .evaluate(&k, Point2::new(old_u, v), 1, 1, flags)
                            .unwrap();
                        let na = a[1][0].cross(a[0][1]).unitize().unwrap();
                        let nb = b[1][0].cross(b[0][1]).unitize().unwrap();
                        // Exact seam normals differ by (1-gamma)*(nB-n0), whose
                        // norm is <=delta/(2(B+r)); v<=.95 avoids the pole.
                        assert!(
                            na.cross(nb).length() <= normal_bound,
                            "R={big_r} u={u} v={v}: normal error={}",
                            na.cross(nb).length()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cylindrical_wall_offsets_refuse_collapsed_or_nonintersecting_offsets() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let ([base, mut cylinder, plane, hollow], old_o, _) = hollow_corner_supports(&k, 3.0);
        let c = Point3::new(20.0, 55.0, 0.0);
        // The ball now rolls inside the B=25 wall. The original corner centre is
        // |O-C|=B-r=22 from its axis, not B+r=28. At q=23 its offset cylinder
        // still has radius 2, but the plane x=23 misses it (distance 3 from C).
        // At q=26 the cylinder's offset radius has itself become negative.
        let o = Point3::new(3.0, 55.0 - 195.0_f64.sqrt(), 0.0);
        let shift = Axis2Placement::from_stored(
            o - old_o,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        cylinder.transform(&k, &shift, None).unwrap();
        let hints = [Vec3::new(1.0, 0.0, 0.0), (c - o).unitize().unwrap()];
        let nf = Vec3::new(0.0, 0.0, 1.0);
        assert!(TightCornerSpec::derive_support_geometry(
            &k,
            &base,
            &cylinder,
            [&plane, &hollow],
            4.0,
            nf,
            hints,
            1e-6,
        )
        .is_ok());
        for radius in [23.0, 26.0, f64::NAN, f64::INFINITY] {
            assert!(TightCornerSpec::derive_support_geometry(
                &k,
                &base,
                &cylinder,
                [&plane, &hollow],
                radius,
                nf,
                hints,
                1e-6,
            )
            .is_err());
        }
        // A cone is not a cylindrical wall. Its tangent plane must not let it enter
        // this construction, even if a section at one height looks like the cylinder.
        let frame =
            Axis2Placement::from_stored(c, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let cone = Surface::from(
            Cone::create_canonical(&k, &frame, 25.0, 24.0, 10.0, false, false).unwrap(),
        );
        assert!(TightCornerSpec::derive_support_geometry(
            &k,
            &base,
            &cylinder,
            [&plane, &cone],
            4.0,
            nf,
            hints,
            1e-6,
        )
        .is_err());
    }

    /// #12127: the chamfer's corner, the chord surface of the round's patch, on the #17346
    /// corner (`O_r` = (28, 8, 10), r = 2, R = 5, P = (25, 5, 10)). Its `v = 0` edge is the arc on
    /// Cr at depth R, its `v = 1` edge the apex P, every `u` section the straight segment between
    /// them (an exact cone, apex P), its seams are `chord_seam_curve` pointwise, and along each
    /// seam `dS/du` runs along the arc's tangent there, the wall's direction, and the tangent
    /// plane's normal `dS/du x dS/dv` is the flanking chamfer plane's, `(n_i + n_F) / sqrt(2)`
    /// (G1). Tolerances are 1e-12 at coordinates near 28: the surface is a rational quotient.
    #[test]
    fn chord_patch_is_the_cone_from_the_arc_to_the_apex_and_g1_to_its_flanks() {
        let k = Kernel::default();
        let n_f = Vec3::new(0.0, 0.0, 1.0);
        let walls = [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)];
        let spec =
            TightCornerSpec::new(Point3::new(28.0, 8.0, 10.0), n_f, walls, 2.0, 5.0).unwrap();
        let p_apex = Point3::new(25.0, 5.0, 10.0);
        assert!(spec.base_apex().unwrap().distance(p_apex) < 1e-12);
        let patch = Surface::from(spec.chord_patch_for_rails(false).unwrap());
        for iu in 0..=20 {
            let u = f64::from(iu) / 20.0;
            let top = patch.evaluate_point(&k, Point2::new(u, 0.0)).unwrap();
            assert!((top.z - 15.0).abs() < 1e-12);
            let radial = Vec3::new(top.x - 28.0, top.y - 8.0, 0.0);
            assert!((radial.length() - 2.0).abs() < 1e-12, "u {u}");
            let apex = patch.evaluate_point(&k, Point2::new(u, 1.0)).unwrap();
            assert!(apex.distance(p_apex) < 1e-12, "u {u}");
            for iv in 1..10 {
                let v = f64::from(iv) / 10.0;
                let p = patch.evaluate_point(&k, Point2::new(u, v)).unwrap();
                let on_line = top + (p_apex - top) * v;
                assert!(p.distance(on_line) < 1e-12, "u {u} v {v}");
            }
        }
        let rulings = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)];
        for ((side, ruling), n_i) in rulings.into_iter().enumerate().zip(walls) {
            let u_const = f64::from(u8::try_from(side).unwrap());
            let seam = Curve::from(spec.chord_seam_curve(side, true).unwrap());
            let n_flank = (n_i + n_f).unitize().unwrap();
            for iv in 0..=20 {
                let v = f64::from(iv) / 20.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u_const, v), 1, 1, EvaluateFlags::default())
                    .unwrap();
                let q = seam.evaluate_point(&k, v).unwrap();
                assert!(eval[0][0].distance(q) < 1e-12, "side {side} v {v}");
                // at the apex (v = 1) the cone's u-derivative vanishes
                if iv < 20 {
                    let du = eval[1][0].unitize().unwrap();
                    assert!(du.cross(ruling).length() < 1e-12, "side {side} v {v}");
                    let normal = eval[1][0].cross(eval[0][1]).unitize().unwrap();
                    assert!(normal.cross(n_flank).length() < 1e-12, "side {side} v {v}");
                }
            }
        }
    }

    /// The ball's surface in a corner, `u` along the arc and `v` from the arc to the apex.
    fn ball_patch(spec: &TightCornerSpec) -> BSplineSurface {
        let (sharp, apex) = (spec.sharp_corner().unwrap(), spec.base_apex().unwrap());
        spec.ball_patch_from_points(false, sharp, apex)
            .unwrap()
            .unwrap()
    }

    /// The ball's surface and the patch bodies saved before #42251 hold: what is said of both. The
    /// flag: whether its `u` lines meet the seams along the flanking rounds' rulings, which only
    /// the old patch's do. A ball's section meets them at an angle, in the same tangent plane.
    fn both_patches(spec: &TightCornerSpec) -> [(Surface, bool); 2] {
        [
            (Surface::from(ball_patch(spec)), false),
            (Surface::from(spec.patch().unwrap()), true),
        ]
    }

    /// #42251: the corner is the surface of a ball of radius `r` whose centre runs `R - r` from
    /// both flanking rounds' axes, so every point `(u, v)` lies `r` from the centre at the seams'
    /// own station `v`, along the surface's normal there; it bends no tighter than `r` (the old
    /// patch bends to 1.77 where `r = 2.5` and `R = 6`), whatever the wedge's angle, and in the
    /// plane, the size or the place it is built.
    #[test]
    fn the_corner_is_the_rolling_balls_surface() {
        let k = Kernel::default();
        let mut specs = Vec::new();
        for &(deg, r, big_r) in &[
            (90.0, 2.5, 6.0),
            (90.0, 2.0, 5.0),
            (90.0, 2.5, 2.6),
            (90.0, 0.5, 9.0),
            (10.0, 2.0, 6.0),
            (60.0, 1.5, 5.0),
            (120.0, 3.0, 7.0),
            (165.0, 1.0, 4.0),
            (174.0, 1.0, 4.0),
        ] {
            for scale in [1.0, 1000.0, 0.01] {
                specs.push(make_spec_angle(deg * PI / 180.0, r * scale, big_r * scale));
            }
        }
        // turned, away from the origin
        let n_f = Vec3::new(2.0, -1.0, 2.0) * (1.0 / 3.0);
        let (e0, e1) = (
            Vec3::new(1.0, 2.0, 0.0) * (1.0 / 5.0_f64.sqrt()),
            n_f.cross(Vec3::new(1.0, 2.0, 0.0) * (1.0 / 5.0_f64.sqrt())),
        );
        specs.push(
            TightCornerSpec::new(Point3::new(310.0, -170.0, 95.0), n_f, [e0, e1], 2.5, 6.0)
                .unwrap(),
        );
        for spec in specs {
            let (r, big_r) = (spec.corner_radius, spec.round_radius);
            let size = 1e-12 * (big_r + spec.axis_origin.max_dimension());
            let apex = spec.base_apex().unwrap();
            let patch = Surface::from(ball_patch(&spec));
            for iv in 0..=16 {
                let v = f64::from(iv) / 16.0;
                // the seams' station: `cos`, `sin` over the weights `[1, 1 / sqrt 2, 1]`
                let mid = 2.0_f64.sqrt() * v * (1.0 - v);
                let w = (1.0 - v) * (1.0 - v) + mid + v * v;
                let (c, s) = (((1.0 - v) * (1.0 - v) + mid) / w, (v * v + mid) / w);
                let centre = spec.axis_origin
                    + (apex - spec.axis_origin) * (1.0 - c)
                    + spec.base_normal * (big_r - (big_r - r) * s);
                for iu in 0..=16 {
                    let u = f64::from(iu) / 16.0;
                    let at = patch
                        .evaluate(&k, Point2::new(u, v), 2, 2, EvaluateFlags::default())
                        .unwrap();
                    let out = at[0][0] - centre;
                    assert!(
                        (out.length() - r).abs() < size,
                        "{spec:?} u {u} v {v}: {} from the centre",
                        out.length()
                    );
                    if iv == 16 {
                        continue;
                    }
                    let (su, sv) = (at[1][0], at[0][1]);
                    let n = su.cross(sv).unitize().unwrap();
                    assert!(n.cross(out).length() < 1e-9 * r, "{spec:?} u {u} v {v}");
                    // the principal curvatures, the roots of `x^2 - 2 mean x + gauss`
                    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
                    let (l, m, q) = (at[2][0].dot(n), at[1][1].dot(n), at[0][2].dot(n));
                    let det = e * g - f * f;
                    let mean = (e * q - 2.0 * f * m + g * l) / (2.0 * det);
                    let gauss = (l * q - m * m) / det;
                    let most = mean.abs() + (mean * mean - gauss).max(0.0).sqrt();
                    assert!(
                        most * r < 1.0 + 1e-6,
                        "{spec:?} u {u} v {v}: bends to {}",
                        1.0 / most
                    );
                }
            }
        }
    }

    /// #42251: a wall's offset of the corner is the surface of the ball with the radius less (or
    /// more) the wall, in the face's own parameters, whichever way round the patch lies: every
    /// point moves by the distance along the normal there. A wall as thick as the ball's radius,
    /// the old patch and a net a little off the ball's surface are left to the face's own offset.
    #[test]
    fn the_corner_offsets_to_a_smaller_or_larger_balls_surface() {
        use crate::blend::blend_corner::tight_spec::offset_ball_patch;
        use crate::nurbs::b_spline_curve::p1::KnotType;
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        let k = Kernel::default();
        let mut specs = vec![
            make_spec_angle(0.5 * PI, 2.5, 6.0),
            make_spec_angle(PI / 9.0, 2.0, 2.5),
            make_spec_angle(5.0 * PI / 6.0, 1.0, 4.0),
            make_spec_angle(168.0 * PI / 180.0, 1.0, 4.0),
        ];
        let e0 = Vec3::new(1.0, 2.0, 0.0) * (1.0 / 5.0_f64.sqrt());
        let n_f = Vec3::new(2.0, -1.0, 2.0) * (1.0 / 3.0);
        specs.push(
            TightCornerSpec::new(
                Point3::new(3100.0, -1700.0, 950.0),
                n_f,
                [e0, n_f.cross(e0)],
                2.5,
                6.0,
            )
            .unwrap(),
        );
        for spec in specs {
            let r = spec.corner_radius;
            for turn in 0..8 {
                let mut face = Surface::from(ball_patch(&spec));
                if turn & 1 != 0 {
                    face.swap_uv(&k).unwrap();
                }
                if turn & 2 != 0 {
                    face.reverse(&k, SurfParamType::U).unwrap();
                }
                if turn & 4 != 0 {
                    face.reverse(&k, SurfParamType::V).unwrap();
                }
                // which way the ball lies: the arc's middle, `v = 0`, whatever the turn
                let on = |uv: Point2| {
                    let p = face.evaluate_point(&k, uv).unwrap();
                    let n = face
                        .evaluate_normal(&k, uv, Side::Left, Side::Left)
                        .unwrap();
                    (p, n.unitize().unwrap())
                };
                let (p, n) = on(Point2::new(0.5, 0.5));
                let centre_side = n.dot(spec.base_apex().unwrap() - p + spec.base_normal * r);
                let towards = if centre_side > 0.0 { 1.0 } else { -1.0 };
                for d in [-3.0 * r, -0.4 * r, 0.4 * r, 0.8 * r, 0.99 * r] {
                    let made = face
                        .create_offset_surface(&k, towards * d, 1e-6)
                        .unwrap()
                        .unwrap();
                    assert!(
                        matches!(made.kind(), SurfaceKind::BSpline(_)),
                        "turn {turn} d {d}: {:?}",
                        made.kind()
                    );
                    for iu in 1..8 {
                        for iv in 1..8 {
                            let uv = Point2::new(f64::from(iu) / 8.0, f64::from(iv) / 8.0);
                            let (p, n) = on(uv);
                            let q = made.evaluate_point(&k, uv).unwrap();
                            let off = q.distance(p + n * (towards * d));
                            assert!(off < 1e-10, "{spec:?} turn {turn} d {d} {uv:?}: {off}");
                        }
                    }
                }
                let SurfaceKind::BSpline(net) = face.kind() else {
                    panic!("a B-spline");
                };
                for d in [r, 1.5 * r] {
                    assert!(offset_ball_patch(net, towards * d, 1e-6).unwrap().is_none());
                }
            }
        }
        let spec = make_spec_angle(0.5 * PI, 2.5, 6.0);
        let old = spec.patch().unwrap();
        assert!(offset_ball_patch(&old, 0.5, 1e-6).unwrap().is_none());
        // off the ball by a micrometre: a corner of another base height
        let (sharp, apex) = (spec.sharp_corner().unwrap(), spec.base_apex().unwrap());
        let near = spec
            .ball_patch_from_points(false, sharp, apex + spec.base_normal * 1e-3)
            .unwrap()
            .unwrap();
        assert!(offset_ball_patch(&near, 0.5, 1e-6).unwrap().is_none());
        // far away too, where only the rounding of the coordinates is allowed for: the corner a
        // million away still is the ball's, and is not with one inner point 5e-5 off
        let mut far = spec;
        far.axis_origin = Point3::new(1e6, 0.0, 0.0);
        let net = ball_patch(&far);
        assert!(offset_ball_patch(&net, 0.5, 1e-6).unwrap().is_some());
        let form = net.gw_nurb().unwrap();
        let (mut points, mut weights) = (Vec::new(), Vec::new());
        for (i, c) in form.rows().flatten().enumerate() {
            let nudge = if i == 13 { 5e-5 } else { 0.0 };
            points.push(Point3::new(c.x / c.w, c.y / c.w, c.z / c.w + nudge));
            weights.push(c.w);
        }
        let knots = [0.0, 1.0];
        let nudged = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 8,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[9, 9],
            u_knots: &knots,
            v_knots: &knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        assert!(offset_ball_patch(&nudged, 0.5, 1e-6).unwrap().is_none());
        // walls two degrees from parallel: no net holds the ball's weights, the old patch's it does
        let narrow = make_spec_angle(178.0 * PI / 180.0, 1.0, 4.0);
        let (sharp, apex) = (narrow.sharp_corner().unwrap(), narrow.base_apex().unwrap());
        assert!(narrow
            .ball_patch_from_points(false, sharp, apex)
            .unwrap()
            .is_none());
        assert!(narrow.patch_from_points(false, sharp, apex).is_ok());
    }

    #[test]
    fn right_angle_17346_points_and_exact_continuity() {
        let k = Kernel::default();
        // #17346 corner at virtual (30, 10, 10): O_r = (28, 8, 10), r = 2, R = 5.
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        assert!(
            spec.sharp_corner()
                .unwrap()
                .distance(Point3::new(30.0, 10.0, 10.0))
                < 1e-13
        );
        assert!(
            spec.base_apex()
                .unwrap()
                .distance(Point3::new(25.0, 5.0, 10.0))
                < 1e-13
        );
        let [v0, v1] = spec.wall_contacts();
        assert!(v0.distance(Point3::new(28.0, 10.0, 10.0)) < 1e-13);
        assert!(v1.distance(Point3::new(30.0, 8.0, 10.0)) < 1e-13);
        let [u0, u1] = spec.wall_rail_ends();
        assert!(u0.distance(Point3::new(28.0, 10.0, 15.0)) < 1e-13);
        assert!(u1.distance(Point3::new(30.0, 8.0, 15.0)) < 1e-13);

        for (patch, along_ruling) in both_patches(&spec) {
            // 1. Top arc (v = 0) lies on cylinder Cr at z = 15 and meets Cr with exact G1.
            for iu in 0..=20 {
                let u = f64::from(iu) / 20.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u, 0.0), 1, 1, EvaluateFlags::default())
                    .unwrap();
                let p = eval[0][0];
                assert!((p.z - 15.0).abs() < 1e-13);
                let radial = Vec3::new(p.x - 28.0, p.y - 8.0, 0.0);
                assert!((radial.length() - 2.0).abs() < 1e-13);
                let dv = eval[0][1].unitize().unwrap();
                assert!((dv.dot(Vec3::new(0.0, 0.0, -1.0)) - 1.0).abs() < 1e-13);
            }

            // 2. Both side seams (u = 0, u = 1) lie on flanking R-cylinders and match seam_curve
            //    identically with exact G1 (the normal is the cylinder's).
            let cyl_axes = [
                (Point3::new(28.0, 5.0, 15.0), Vec3::new(-1.0, 0.0, 0.0)),
                (Point3::new(25.0, 8.0, 15.0), Vec3::new(0.0, -1.0, 0.0)),
            ];
            for (side, (u_const, (c_orig, c_dir))) in [(0.0, cyl_axes[0]), (1.0, cyl_axes[1])]
                .into_iter()
                .enumerate()
            {
                let seam = Curve::from(spec.seam_curve(side, true).unwrap());
                for iv in 0..=20 {
                    let v = f64::from(iv) / 20.0;
                    let eval = patch
                        .evaluate(&k, Point2::new(u_const, v), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let p = eval[0][0];
                    let q = seam.evaluate_point(&k, v).unwrap();
                    assert!(p.distance(q) < 1e-13, "side {side} v={v}: p={p:?} q={q:?}");

                    // Distance to flanking R-cylinder axis is identically R = 5.
                    let off = p - c_orig;
                    let perp = off - c_dir * off.dot(c_dir);
                    assert!((perp.length() - 5.0).abs() < 1e-13);

                    // Exact G1: for v < 1, the normal is the cylinder's there.
                    if iv < 20 {
                        let normal = eval[1][0].cross(eval[0][1]).unitize().unwrap();
                        assert!(normal.cross(perp).length() < 5.0 * 1e-13);
                        let du = eval[1][0].unitize().unwrap();
                        assert!(!along_ruling || du.cross(c_dir).length() < 1e-13);
                    }
                }
            }

            // 3. Pole v = 1 collapses to floor apex P and dv is purely horizontal (G1 to floor F).
            let p_apex = spec.base_apex().unwrap();
            for iu in 0..=10 {
                let u = f64::from(iu) / 10.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u, 1.0), 1, 1, EvaluateFlags::default())
                    .unwrap();
                assert!(eval[0][0].distance(p_apex) < 1e-13);
                let dv = eval[0][1].unitize().unwrap();
                assert!(dv.z.abs() < 1e-13);
            }
        }
    }

    #[test]
    fn general_wedge_angles_regular_non_folding_and_g1() {
        let k = Kernel::default();
        for &(deg, r, big_r) in &[
            (30.0, 2.0, 6.0),
            (60.0, 1.5, 5.0),
            (90.0, 2.0, 5.0),
            (120.0, 3.0, 7.0),
            (165.0, 1.0, 4.0),
        ] {
            let spec = make_spec_angle(deg * PI / 180.0, r, big_r);
            for (patch, along_ruling) in both_patches(&spec) {
                let [v0, v1] = spec.wall_contacts();
                let [t0, t1] = spec.flanking_wall_tangents().unwrap();
                let p_apex = spec.base_apex().unwrap();

                // Check floor apex distance to both walls is R.
                assert!(((p_apex - v0).dot(spec.wall_normals[0]) - big_r).abs() < 1e-12);
                assert!(((p_apex - v1).dot(spec.wall_normals[1]) - big_r).abs() < 1e-12);

                // Check interior normals are non-zero and consistent (never fold).
                let mut ref_sign = None;
                for iu in 1..10 {
                    let u = f64::from(iu) / 10.0;
                    for iv in 1..10 {
                        let v = f64::from(iv) / 10.0;
                        let eval = patch
                            .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                            .unwrap();
                        let n = eval[1][0].cross(eval[0][1]);
                        assert!(
                            n.length() > 1e-8,
                            "degenerate normal at deg={deg}, u={u}, v={v}"
                        );
                        let s = n.dot(spec.base_normal).signum();
                        assert_ne!(s, 0.0);
                        if let Some(rs) = ref_sign {
                            assert_eq!(s, rs, "normal flipped at deg={deg}, u={u}, v={v}");
                        } else {
                            ref_sign = Some(s);
                        }
                    }
                }

                // Check exact G1 along both side seams: the normal is the flanking round's, whose
                // axis runs along the wall through a point `R` over the base and `R` from it.
                let centre = p_apex + spec.base_normal * big_r;
                for (u_const, t_wall) in [(0.0, t0), (1.0, t1)] {
                    for iv in 0..10 {
                        let v = f64::from(iv) / 10.0;
                        let eval = patch
                            .evaluate(&k, Point2::new(u_const, v), 1, 1, EvaluateFlags::default())
                            .unwrap();
                        let normal = eval[1][0].cross(eval[0][1]).unitize().unwrap();
                        let off = eval[0][0] - centre;
                        let radial = off - t_wall * off.dot(t_wall);
                        assert!((radial.length() - big_r).abs() < 1e-12);
                        assert!(normal.cross(radial).length() < big_r * 1e-12);
                        let du = eval[1][0].unitize().unwrap();
                        assert!(!along_ruling || du.cross(t_wall).length() < 1e-12);
                    }
                }
            }
        }
    }

    #[test]
    fn equal_radius_limit_is_exact_sphere() {
        let k = Kernel::default();
        let spec = make_spec_angle(0.5 * PI, 3.0, 3.0);
        let centre = spec.axis_origin + spec.base_normal * 3.0;
        assert!(spec.base_apex().unwrap().distance(spec.axis_origin) < 1e-13);

        for (patch, _) in both_patches(&spec) {
            for iu in 0..=10 {
                let u = f64::from(iu) / 10.0;
                for iv in 0..=10 {
                    let v = f64::from(iv) / 10.0;
                    let p = patch.evaluate_point(&k, Point2::new(u, v)).unwrap();
                    assert!((p.distance(centre) - 3.0).abs() < 1e-13);
                }
            }
        }
    }

    #[test]
    fn cylinder_seam_uv_lift_is_exact_on_surf_of_revolution() {
        let k = Kernel::default();
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        // Build the exact flanking R=5 cylinder along wall y=10 (x in [12, 28]) just as
        // cylinder_fillet_geom_parts_of does: SurfOfRevolution with swap_uv.
        let gen = BSplineCurve::create_line_segment(
            3,
            Point3::new(12.0, 10.0, 15.0),
            Point3::new(28.0, 10.0, 15.0),
        )
        .unwrap();
        let mut rev = SurfOfRevolution::create_canonical(
            &k,
            Curve::from(gen),
            Point3::new(12.0, 5.0, 15.0),
            Vec3::new(-1.0, 0.0, 0.0),
            false,
        )
        .unwrap();
        let mut dom = rev.step_uv_domain();
        dom.max.x = 90.0;
        rev.adjust_step_uv_domain(&k, &dom).unwrap();
        let mut cyl = Surface::from(rev);
        cyl.swap_uv(&k).unwrap();

        for from_wall_to_floor in [true, false] {
            let seam_3d = Curve::from(spec.seam_curve(0, from_wall_to_floor).unwrap());
            let uv = TightCornerSpec::cylinder_seam_uv_curve(&k, &mut cyl, &seam_3d, 1e-6)
                .unwrap()
                .expect("exact rational cubic UV lift should succeed on cylinder");
            for i in 0..=40 {
                let s = f64::from(i) / 40.0;
                let p_uv = uv.evaluate_point(s).unwrap();
                let on_cyl = cyl.evaluate_point(&k, Point2::new(p_uv.x, p_uv.y)).unwrap();
                let on_3d = seam_3d.evaluate_point(&k, s).unwrap();
                assert!(
                    on_cyl.distance(on_3d) < 1e-12,
                    "s={s}: dist={}",
                    on_cyl.distance(on_3d)
                );
            }
        }
    }

    /// The flanking circle turns through `acos(sin(a)) = 90 degrees - a`.
    /// At -2 degrees that is 92 degrees: the cylinder has two quadratic spans,
    /// while the 3D seam is still one conic. Its UV pullback must split where the
    /// seam crosses the cylinder's middle meridian. One rational cubic cannot
    /// invert both circle spans. The old lift returns `None` for this case.
    /// The zero and positive drafts retain the already-working one-span neighbors.
    #[test]
    fn inclined_seam_lift_crosses_cylinder_knots_in_both_uv_orders() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::NurbCircleParam;
        use crate::nurbs::b_spline_surface::BSplineSurface;

        let k = Kernel::default();
        let radius = 8.0_f64;
        for degrees in [0.0_f64, -2.0, 2.0] {
            let angle = degrees.to_radians();
            let (sine, cosine) = det::sin_cos(angle);
            let origin = 30.0 * det::tan(angle) + 5.0 / cosine;
            let spec = TightCornerSpec::new(
                Point3::new(origin, origin, 30.0),
                Vec3::new(0.0, 0.0, -1.0),
                [Vec3::new(cosine, 0.0, -sine), Vec3::new(0.0, cosine, -sine)],
                5.0,
                radius,
            )
            .unwrap();
            let centre = spec.base_apex().unwrap() + spec.base_normal * radius;
            let mut placement = Axis2Placement::default();
            placement
                .set_canonical(
                    centre - Vec3::new(0.0, 20.0, 0.0),
                    Vec3::new(-cosine, 0.0, sine),
                    Vec3::new(sine, 0.0, cosine),
                )
                .unwrap();
            for swapped in [false, true] {
                let mut cylinder = Surface::from(
                    BSplineSurface::create_cone_patch(
                        &placement,
                        radius,
                        radius,
                        0.0,
                        90.0 - degrees,
                        60.0,
                        NurbCircleParam::Quadratic,
                    )
                    .unwrap(),
                );
                if swapped {
                    cylinder.swap_uv(&k).unwrap();
                }
                for forward in [false, true] {
                    let seam = Curve::from(spec.seam_curve(0, forward).unwrap());
                    let uv =
                        TightCornerSpec::cylinder_seam_uv_curve(&k, &mut cylinder, &seam, 1e-6)
                            .unwrap()
                            .expect("the conic lifts exactly across the cylinder's knots");
                    for j in 0..=64 {
                        let t = f64::from(j) / 64.0;
                        let parameter = uv.evaluate_point(t).unwrap();
                        let actual = cylinder
                            .evaluate_point(&k, Point2::new(parameter.x, parameter.y))
                            .unwrap();
                        let expected = seam.evaluate_point(&k, t).unwrap();
                        assert!(
                            actual.distance(expected) < 1e-11,
                            "draft {degrees}, swapped {swapped}, forward {forward}, t {t}"
                        );
                    }
                }
            }
        }
    }

    /// The app's wall/base rail order is `[wall, base]` at both joins. Its cylinder
    /// starts (or ends, on the other flank) at `U + R*n`, rather than twenty millimetres
    /// behind the seam. Match `cylinder_fillet_geom_parts_of`: choose the positive
    /// sweep about the station direction, then put the ruling in U.
    fn trimmed_flanking_cylinder(
        k: &Kernel,
        spec: TightCornerSpec,
        side: usize,
        axis_forward: bool,
        swapped: bool,
        degrees: f64,
    ) -> Surface {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::NurbCircleParam;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::cone::Cone;

        let normal = spec.wall_normals[side];
        let wall = spec.wall_rail_ends()[side];
        let away = spec.flanking_wall_tangents().unwrap()[side];
        let far = if away.x.abs() > 0.5 { 60.0 } else { 40.0 };
        let length = far - wall.dot(away);
        let centre = wall + normal * spec.round_radius;
        let (start, axis) = if axis_forward {
            (centre, away)
        } else {
            (centre + away * length, -away)
        };
        let (wall_radial, base_radial) = (-normal, -spec.base_normal);
        let x_axis = if axis.dot(wall_radial.cross(base_radial)) > 0.0 {
            wall_radial
        } else {
            base_radial
        };
        let y_axis = axis.cross(x_axis).unitize().unwrap();
        let mut placement = Axis2Placement::default();
        placement.set_canonical(start, x_axis, y_axis).unwrap();
        let mut patch = BSplineSurface::create_cone_patch(
            &placement,
            spec.round_radius,
            spec.round_radius,
            0.0,
            90.0 - degrees,
            length,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        if swapped {
            patch.swap_uv().unwrap();
        }
        let mut cone = Cone::new_bounded(
            placement.origin(),
            placement.x_axis(),
            placement.y_axis(),
            spec.round_radius,
            spec.round_radius,
            0.0,
            90.0 - degrees,
            length,
            swapped,
            false,
            false,
        );
        cone.reparameterize(k, &patch.natural_uv_domain()).unwrap();
        Surface::from(cone)
    }

    /// O=(30*t+5/c,30*t+5/c,30), C=(q,q,30-R), q=30*t+R*(1-s)/c.
    /// Write the first seam's plane as x=Vx+A*(y-30*t)+B*(z-30), where
    /// A=(q-Vx)/(q-30*t), B=t*(1-A). On its radius-R circle the minimum x is
    /// q-R*B-R*sqrt(A*A+B*B), when that radial direction is within the arc.
    /// At -2 degrees, R8 this is 4.2261628763, behind Ux=4.2384469445 by
    /// 0.0122840682 mm. Endpoints alone fit the cylinder, but the interior does not.
    /// Without axial continuation the bounded lift cannot represent that interior point.
    /// Both test entry points below therefore fail without the domain correction.
    /// The zero and positive drafts are in-domain neighbors: require their stored
    /// surface data and evaluations to remain identical. Swap walls, UV axes,
    /// axial direction and seam direction; reflect and turn the whole frame.
    fn check_analytic_cylinder_seam_lift(x_sign: f64, y_sign: f64) {
        use crate::blend::fillet_section::station::as_b_spline;

        let k = Kernel::default();
        let transform = |p: Point3| Point3::new(x_sign * p.x, y_sign * p.y, p.z);
        for (degrees, radius) in [(0.0_f64, 6.0), (2.0, 5.1), (-2.0, 8.0)] {
            let angle = degrees.to_radians();
            let (sine, cosine) = det::sin_cos(angle);
            let origin = 30.0 * det::tan(angle) + 5.0 / cosine;
            let normals = [Vec3::new(cosine, 0.0, -sine), Vec3::new(0.0, cosine, -sine)];
            for walls in [normals, [normals[1], normals[0]]] {
                let spec = TightCornerSpec::new(
                    transform(Point3::new(origin, origin, 30.0)),
                    Vec3::new(0.0, 0.0, -1.0),
                    walls.map(transform),
                    5.0,
                    radius,
                )
                .unwrap();
                for side in [0, 1] {
                    for axis_forward in [false, true] {
                        for swapped in [false, true] {
                            for forward in [false, true] {
                                let mut cyl = trimmed_flanking_cylinder(
                                    &k,
                                    spec,
                                    side,
                                    axis_forward,
                                    swapped,
                                    degrees,
                                );
                                let original = cyl.clone();
                                let before = cyl.natural_uv_domain_with_nurb(&k).unwrap();
                                let seam = Curve::from(spec.seam_curve(side, forward).unwrap());
                                let uv = TightCornerSpec::cylinder_seam_uv_curve(
                                    &k, &mut cyl, &seam, 1e-6,
                                )
                                .unwrap()
                                .expect(
                                    "the seam lifts on the cylinder including its axial overhang",
                                );
                                let after = cyl.natural_uv_domain_with_nurb(&k).unwrap();
                                if degrees < 0.0 {
                                    assert_ne!(before, after, "the outward seam needs axial room");
                                } else {
                                    assert_eq!(before, after);
                                    assert_eq!(
                                        as_b_spline(&k, &cyl)
                                            .unwrap()
                                            .unwrap()
                                            .canonical()
                                            .unwrap(),
                                        as_b_spline(&k, &original)
                                            .unwrap()
                                            .unwrap()
                                            .canonical()
                                            .unwrap()
                                    );
                                }
                                for j in 0..=64 {
                                    let t = f64::from(j) / 64.0;
                                    let parameter = uv.evaluate_point(t).unwrap();
                                    let actual = cyl
                                        .evaluate_point(&k, Point2::new(parameter.x, parameter.y))
                                        .unwrap();
                                    let expected = seam.evaluate_point(&k, t).unwrap();
                                    assert!(actual.distance(expected) < 1e-11);
                                    if degrees >= 0.0 {
                                        let old = original
                                            .evaluate_point(
                                                &k,
                                                Point2::new(parameter.x, parameter.y),
                                            )
                                            .unwrap();
                                        assert_eq!(
                                            actual.to_array().map(f64::to_bits),
                                            old.to_array().map(f64::to_bits)
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn analytic_cylinder_seam_lift_keeps_one_span_neighbors() {
        check_analytic_cylinder_seam_lift(1.0, 1.0);
    }

    #[test]
    fn analytic_cylinder_seam_lift_survives_mirroring_and_turning() {
        check_analytic_cylinder_seam_lift(-1.0, 1.0);
        check_analytic_cylinder_seam_lift(-1.0, -1.0);
    }

    #[test]
    fn the_old_patchs_closed_form_volume_matches_numerical_integration() {
        let k = Kernel::default();
        // The volume #17346's part had with this patch (before #42251): 14204.941040741446 mm^3.
        let spec = make_spec_angle(0.5 * PI, 2.0, 5.0);
        let two_corners = 2.0 * spec.corner_volume_delta().unwrap();
        let straight = 20.0 * (1.0 - 0.25 * PI) * 25.0;
        let base_with_r2 = 14000.0 + 2.0 * 10.0 * (1.0 - 0.25 * PI) * 4.0;
        let total = base_with_r2 + straight + two_corners;
        assert!((total - 14_204.941_040_741_446).abs() < 1e-11);

        // Verify patch_volume_delta by midpoint surface quadrature of int z dA over patch
        // for 60 deg, 90 deg, and 120 deg!
        for &(deg, r, big_r) in &[(60.0, 2.0, 5.0), (90.0, 2.0, 5.0), (120.0, 3.0, 7.0)] {
            let s = make_spec_angle(deg * PI / 180.0, r, big_r);
            let patch = Surface::from(s.patch().unwrap());
            let z0 = s.axis_origin.z;
            let n = 80_usize;
            let h = 1.0 / (n as f64);
            let mut vol = 0.0;
            for iu in 0..n {
                let u = (iu as f64 + 0.5) * h;
                for iv in 0..n {
                    let v = (iv as f64 + 0.5) * h;
                    let eval = patch
                        .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let p = eval[0][0];
                    let da_z = eval[1][0].cross(eval[0][1]).z.abs();
                    vol += (p.z - z0) * da_z * h * h;
                }
            }
            let exact = s.patch_volume_delta().unwrap();
            assert!(
                (vol - exact).abs() < 1e-3 * exact,
                "deg={deg}: num={vol} exact={exact}"
            );
        }
    }

    /// A square corner turned in space: its normals' dot products are a few ulps, not zero.
    /// The volumes are those of the upright corner; a wall leaning by 0.01 is refused.
    #[test]
    fn closed_form_volume_of_a_turned_square_corner() {
        let upright = make_spec_angle(0.5 * PI, 2.0, 5.0);
        let nf = Vec3::new(1.0, 2.0, 3.0) * (1.0 / 14.0_f64.sqrt());
        let n0 = Vec3::new(2.0, -1.0, 0.0) * (1.0 / 5.0_f64.sqrt());
        let n1 = nf.cross(n0);
        let corner = |w1| TightCornerSpec::new(Point3::new(1.0, 2.0, 3.0), nf, [n0, w1], 2.0, 5.0);
        let turned = corner(n1).unwrap();
        for (got, want) in [
            (turned.patch_volume_delta(), upright.patch_volume_delta()),
            (turned.corner_volume_delta(), upright.corner_volume_delta()),
        ] {
            let (got, want) = (got.unwrap(), want.unwrap());
            assert!((got - want).abs() < 1e-13 * want, "{got} {want}");
        }
        let leaning = corner(n1 * (1.0 - 1e-4_f64).sqrt() + nf * 0.01).unwrap();
        assert!(leaning.patch_volume_delta().is_err());
        assert!(leaning.corner_volume_delta().is_err());
    }

    #[test]
    fn hostile_inputs_refused_cleanly() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let nf = Vec3::new(0.0, 0.0, 1.0);
        let n0 = Vec3::new(0.0, -1.0, 0.0);
        let n1 = Vec3::new(-1.0, 0.0, 0.0);

        assert!(TightCornerSpec::new(o, nf, [n0, n1], 0.0, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], -1.0, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], 5.0, 2.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], f64::NAN, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n0], 2.0, 5.0).is_err()); // parallel walls
        assert!(TightCornerSpec::new(o, nf, [n0, -n0], 2.0, 5.0).is_err()); // anti-parallel
        assert!(TightCornerSpec::new(o, nf, [Vec3::new(0.0, -1.0, 0.2), n1], 2.0, 5.0).is_err());
        // Scaling a normal changes n.(X-O)=-r to a plane r/|n| from O.
        // Normalization may remove roundoff in a unit direction, not move that support.
        assert!(TightCornerSpec::new(o, 2.0 * nf, [n0, n1], 2.0, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [2.0 * n0, n1], 2.0, 5.0).is_err());
    }

    #[test]
    fn definition_record_round_trip_transform_and_perturbation_refusal() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::convert::{corner_rebuild, corner_to_record};
        use crate::surface::procedural_blend::corner::CornerKind;
        use crate::surface::procedural_blend::record::{CornerRecord, SupportRecord};

        let k = Kernel::default();
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        let dom = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let base = Surface::from(Plane::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let mut cyl_frame = Axis2Placement::default();
        cyl_frame
            .set_canonical(
                Point3::new(28.0, 8.0, 10.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            )
            .unwrap();
        let cylinder = Surface::from(
            Cone::create_canonical(&k, &cyl_frame, 2.0, 2.0, 10.0, false, false).unwrap(),
        );
        let wall0 = Surface::from(Plane::new(
            Point3::new(28.0, 10.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let wall1 = Surface::from(Plane::new(
            Point3::new(30.0, 8.0, 10.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));

        let parts = spec
            .build_fillet_geom_parts(&k, &base, &cylinder, [&wall0, &wall1], true, 1e-6)
            .unwrap();
        let surf = parts.surface;

        // Check definition kind, exactness, bound 0.0, all 4 real supports, and recertification 0.0.
        let pb = surf
            .procedural_blend()
            .expect("must carry corner definition");
        let corner_def = pb.corner().unwrap();
        assert_eq!(corner_def.kind(), CornerKind::TightCorner);
        assert!(corner_def.is_exact());
        assert_eq!(corner_def.bound(), 0.0);
        assert_eq!(pb.bound(), 0.0);
        for i in 0..4 {
            assert!(corner_def.support(i).is_some(), "missing support {i}");
        }
        assert!(corner_def.support(4).is_none());
        assert_eq!(pb.recertify(&k).unwrap(), 0.0);

        // JSON record round-trip and exact equality.
        let rec = corner_to_record(&k, &surf).unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        let back = corner_rebuild(&k, &serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(corner_to_record(&k, &back).unwrap(), rec);

        // Rigid motion + uniform scale keeps recertification passing and reports exact distance 0.0.
        let mut moved = surf.copy(&k).unwrap();
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(
                Point3::new(15.0, -7.0, 3.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            )
            .unwrap();
        moved
            .transform(&k, &frame, Some(Vec3::new(2.5, 2.5, 2.5)))
            .unwrap();
        let moved_pb = moved.procedural_blend().unwrap();
        assert_eq!(moved_pb.bound(), 0.0);
        assert_eq!(moved_pb.recertify(&k).unwrap(), 0.0);

        // A body saved before #42251 holds the biquadratic patch: it is read as it was, and moves.
        let CornerRecord::TightCorner(ref now) = rec else {
            panic!("expected TightCorner record");
        };
        let mut before = now.clone();
        let old = Surface::from(spec.patch_for_rails(true).unwrap());
        before.net = {
            let mut held = old;
            held.set_corner_definition(corner_def.clone());
            let CornerRecord::TightCorner(r) = corner_to_record(&k, &held).unwrap() else {
                panic!("expected TightCorner record");
            };
            r.net
        };
        assert_ne!(before.net, now.net);
        let before = CornerRecord::TightCorner(before);
        let mut read = corner_rebuild(&k, &before).unwrap();
        assert_eq!(corner_to_record(&k, &read).unwrap(), before);
        read.transform(&k, &frame, Some(Vec3::new(2.5, 2.5, 2.5)))
            .unwrap();
        assert_eq!(read.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);

        // SwapUV keeps recertification passing.
        let mut swapped = surf.copy(&k).unwrap();
        swapped.swap_uv(&k).unwrap();
        assert_eq!(
            swapped.procedural_blend().unwrap().recertify(&k).unwrap(),
            0.0
        );

        // 1. Perturbed net control point is refused.
        let CornerRecord::TightCorner(ref orig) = rec else {
            panic!("expected TightCorner record");
        };
        let mut bad_net = orig.clone();
        bad_net.net.points[0][0] += 0.01;
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_net)).is_err());

        // 2. Perturbed base plane support is refused even when spec + net are untouched.
        let mut bad_base = orig.clone();
        if let SupportRecord::Nurbs { ref mut form, .. } = bad_base.base {
            for pt in &mut form.points {
                pt[2] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_base)).is_err());

        // 3. Perturbed wall plane support is refused even when spec + net are untouched.
        let mut bad_wall = orig.clone();
        if let SupportRecord::Nurbs { ref mut form, .. } = bad_wall.walls[0] {
            for pt in &mut form.points {
                pt[1] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_wall)).is_err());

        // 4. Perturbed cylinder support is refused even when spec + net are untouched.
        let mut bad_cyl = orig.clone();
        if let SupportRecord::Nurbs {
            ref mut form,
            ref mut revolution,
            ..
        } = bad_cyl.cylinder
        {
            for pt in &mut form.points {
                pt[0] += 0.05;
            }
            if let Some(rev) = revolution.as_mut() {
                rev.origin[0] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_cyl)).is_err());
    }

    #[test]
    fn convex_outer_box_corner_dual_is_exact_g1() {
        let k = Kernel::default();
        // Outer convex corner of [0, 40] x [0, 20] x [0, 20] at (40, 20, 20), vertical r = 2,
        // top perimeter R = 5: ball-side normals point inward into material!
        let spec = TightCornerSpec::new(
            Point3::new(38.0, 18.0, 20.0),
            Vec3::new(0.0, 0.0, -1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        assert!(
            spec.sharp_corner()
                .unwrap()
                .distance(Point3::new(40.0, 20.0, 20.0))
                < 1e-13
        );
        assert!(
            spec.base_apex()
                .unwrap()
                .distance(Point3::new(35.0, 15.0, 20.0))
                < 1e-13
        );
        let [u0, u1] = spec.wall_rail_ends();
        assert!(u0.distance(Point3::new(38.0, 20.0, 15.0)) < 1e-13);
        assert!(u1.distance(Point3::new(40.0, 18.0, 15.0)) < 1e-13);

        for (patch, _) in both_patches(&spec) {
            // v = 0 arc sits on cylinder at z = 15 with dv pointing along +z (-base_normal).
            for iu in 0..=10 {
                let u = f64::from(iu) / 10.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u, 0.0), 1, 1, EvaluateFlags::default())
                    .unwrap();
                assert!((eval[0][0].z - 15.0).abs() < 1e-13);
                let dv = eval[0][1].unitize().unwrap();
                assert!((dv.dot(Vec3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-13);
            }
            // v = 1 pole collapses to (35, 15, 20) tangent to top plane z = 20.
            for iu in 0..=10 {
                let u = f64::from(iu) / 10.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u, 1.0), 1, 1, EvaluateFlags::default())
                    .unwrap();
                assert!(eval[0][0].distance(Point3::new(35.0, 15.0, 20.0)) < 1e-13);
                assert!(eval[0][1].unitize().unwrap().z.abs() < 1e-13);
            }
        }
    }
}
