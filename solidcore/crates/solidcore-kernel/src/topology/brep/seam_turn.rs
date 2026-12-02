//! (not upstream) A face's seam turned about its surface's axis on an existing body: the face
//! given its own surface placed again about that axis, its seam edges taken out and the seam
//! of the placed surface put in.
//!
//! Upstream: none (#19505). A seam is the surface's parameterisation, not a feature of the body
//! (#2864): the same face on the same point set, its seam on another ruling. The surface comes
//! from [`crate::surface::step_seam::seam_into_widest_gap`], which turns a closed surface about
//! its own axis and keeps its kind.
//!
//! | Rust          | What                                                              |
//! |---------------|-------------------------------------------------------------------|
//! | [`turn_seam`] | the face's seam edges out, the turned surface in, its seam made   |
//! | [`join_split_ends`] | a face's vertices a seam split taken out, its edges joined   |
//!
//! Deviations: none (not a port). No recursion.

use crate::error::{EntityRef, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::surface::Surface;
use crate::topology::brep::{p2, p3, p4, p5};
use crate::topology::edge::NotifyEnv;
use crate::topology::face::{p1 as face1, p3 as face3, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "topology::brep::seam_turn::turn_seam";

/// Gives face `f` the surface `turned`, which is `f`'s own surface placed again about its axis
/// (the same point set, its seam on another ruling), in one edit ([`p3::edit_brep`], so the
/// body's attributes follow the splits and joins):
///
/// 1. the face's seam edges (both sides on `f`, [`edge::is_seam`]) are deleted, the face keeping
///    its surface ([`p4::delete_edge`]);
/// 2. the surface is replaced and the face's UV trim curves dropped ([`p2::replace_surface`]);
/// 3. the seam of `turned` is completed ([`face1::complete_merged_face_seam`]: the edges it
///    crosses are split at new vertices), and a seam edge made as a curve on the surface is
///    given that iso curve exactly as a B-spline ([`face1::store_imported_seam_curve`]);
/// 4. each vertex the old seam ended at that now only joins two edges between the same faces,
///    G1 there (within the kernel's angular tolerance), is taken out and the two edges joined
///    ([`p5::delete_topological_vertex_joining`]): they are pieces of the two faces' one
///    intersection curve, which only the seam split. `IsTopologicalVertex` is not asked: it
///    wants the two curves' parameters equal at the vertex, and two arcs a seam split are two
///    curve objects with their own parameters;
/// 5. the face's UV trim curves are made again on the turned parameterisation
///    ([`face3::create_uv_trim_curves_notified`]).
///
/// The face keeps its id and its attributes. The caller answers for `turned` being `f`'s
/// surface turned. A face with no seam edge is given the surface and its seam all the same.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a face without a surface; those of the steps. On an error
/// the body is left as the failing step left it: the caller works on a copy.
pub fn turn_seam(k: &mut Kernel, b: &mut Brep, f: FaceId, turned: Surface) -> Result<()> {
    if b.face(f)?.surface.is_none() {
        return Err(SolidError::invalid_input(OP, "a face without a surface"));
    }
    let mut seams: Vec<EdgeId> = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        if seams.contains(&e) {
            continue;
        }
        if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
            seams.push(e);
        }
    }
    let mut ends: Vec<VertexId> = Vec::new();
    for &e in &seams {
        let (a, z) = edge::start_end_vertices(b, e)?;
        for v in [a, z].into_iter().flatten() {
            if !ends.contains(&v) {
                ends.push(v);
            }
        }
    }
    p3::edit_brep(k, b, |k, b, scope| {
        for &e in &seams {
            let mut env = p4::DeleteEnv::from_notify(scope.env);
            p4::delete_edge(k, b, &mut env, e, Some(f))?;
        }
        let face_ref = (scope.env.key_of)(EntityRef::Face(f));
        p2::replace_surface(
            k,
            b,
            scope.env,
            f,
            turned,
            face_ref,
            p2::OldSurface::Delete,
            false,
        )?;
        face1::complete_merged_face_seam(k, b, Some(&mut *scope.env), f)?;
        // the seam put in is the surface's iso curve on it, a curve on the surface: stored as
        // that iso curve exactly, a B-spline the record carries (a B-spline surface's or an
        // extrusion's seam; an analytic surface's seam is a line or a conic already)
        for e in face4::edges(b, f, None, false, None)? {
            let on_surface = matches!(
                b.edge(e)?
                    .curve
                    .as_ref()
                    .map(crate::curve::curve::Curve::kind),
                Some(crate::curve::curve::CurveKind::CrvOnSurf(_))
            );
            if on_surface && edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                face1::store_imported_seam_curve(k, b, e, scope.env)?;
            }
        }
        join_at(k, b, scope.env, &ends)?;
        face1::remove_uv_trim_curves_with_notifications(b, f, scope.env)?;
        face3::create_uv_trim_curves_notified(k, b, f, true, None, Some(&mut *scope.env))?;
        Ok(())
    })
}

/// Each vertex of `ends` that joins only two edges between the same faces, G1 there (within
/// the kernel's angular tolerance), taken out and the two edges joined
/// ([`p5::delete_topological_vertex_joining`]): they are pieces of the two faces' one
/// intersection curve, which only a seam split. `IsTopologicalVertex` is not asked: it wants
/// the two curves' parameters equal at the vertex, and two arcs a seam split are two curve
/// objects with their own parameters. A vertex the body no longer has, or one that joins
/// anything else, stays as it is.
fn join_at(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>, ends: &[VertexId]) -> Result<()> {
    for &v in ends {
        if !b.vertex_list().contains(&v) {
            continue;
        }
        let at = vertex::edges(b, v, None)?;
        let [a, z] = at.as_slice() else {
            continue;
        };
        if a == z {
            continue;
        }
        let (mut fa, mut fz) = (edge::faces(b, *a, None)?, edge::faces(b, *z, None)?);
        fa.sort();
        fz.sort();
        if fa != fz {
            continue;
        }
        let (g1, _) = crate::blend::fillet_corner::g1::test_g1_continuity(
            k,
            b,
            Some(v),
            Some(*a),
            Some(*z),
            k.tolerances.ang_tol_deg,
        )?;
        if !g1 || at_a_pole(k, b, v, &fa)? {
            continue;
        }
        p5::delete_topological_vertex_joining(k, b, true, Some(v), None, Some(&mut *env))?;
    }
    Ok(())
}

/// Whether vertex `v` lies on a pole of the surface of one of `faces`: a face's pole must be
/// marked by a vertex, so the vertex stays even where the two edges through it are one curve
/// (a half sphere's rim meridian through its pole, the cap's two faces joined across the seam
/// that ended there).
fn at_a_pole(k: &Kernel, b: &Brep, v: VertexId, faces: &[FaceId]) -> Result<bool> {
    let at = vertex::point(b, v)?;
    let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
    for &f in faces {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        let singular = surface.get_singularities(k, true, false)?;
        let poles = singular.pole_points.unwrap_or([Point3::UNDEF; 4]);
        if poles
            .iter()
            .any(|p| !p.is_undef() && p.distance(at) <= within)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The vertices `ends` of face `f` of `b` taken out where a seam split the edges through
/// them, as [`turn_seam`] takes out the vertices its old seam ended at ([`join_at`]), in one
/// edit ([`p3::edit_brep`]), and the face's UV trim curves made again. For two faces on one
/// surface joined across the edge that split them at its seam: the edge's two vertices then
/// split the curves of the joined face's boundary.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a face without a surface; those of the joins and of
/// making the trims. On an error the body is left as the failing step left it: the caller
/// works on a copy.
pub fn join_split_ends(k: &mut Kernel, b: &mut Brep, f: FaceId, ends: &[VertexId]) -> Result<()> {
    if b.face(f)?.surface.is_none() {
        return Err(SolidError::invalid_input(OP, "a face without a surface"));
    }
    p3::edit_brep(k, b, |k, b, scope| {
        join_at(k, b, scope.env, ends)?;
        face1::remove_uv_trim_curves_with_notifications(b, f, scope.env)?;
        face3::create_uv_trim_curves_notified(k, b, f, true, None, Some(&mut *scope.env))?;
        Ok(())
    })
}

/// Two faces of a body on one closed surface that its seam splits apart, neither wrapping it
/// (the shell's `seam_split`, a blend's chain's `seam_pieces`): the edge between them, its two vertices, and the surface
/// the two faces are given, turned so that its seam lies in the middle of the widest gap
/// they leave round the axis.
#[derive(Debug, Clone)]
pub struct SeamSplit {
    /// The edge between the two faces, on the seam.
    pub edge: EdgeId,
    /// The two faces the seam splits apart.
    pub faces: [FaceId; 2],
    /// The edge's two vertices.
    pub ends: [VertexId; 2],
    /// The faces' surface as it is.
    pub was: Surface,
    /// The surface both faces are given, its seam turned into the gap they leave.
    pub turned: Surface,
}

/// The seam split `split` joined on a copy of `b`, which replaces `b` where the join
/// builds: both faces given the turned surface ([`turn_seam`]), whose seam then crosses
/// neither, the edge between them taken out, the faces merged ([`p5::remove_topological_joins`],
/// which takes out only a join that needs no tolerance to grow), and the edge's two vertices
/// taken out where they split one curve of the joined face's boundary ([`join_split_ends`]).
/// `None` then; otherwise the cause, and `b` as it was.
///
/// # Errors
///
/// Those of copying `b`; a cancellation, or an unported step, of a turn or the join.
pub fn join_on_copy(k: &mut Kernel, b: &mut Brep, split: &SeamSplit) -> Result<Option<SolidError>> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    let mut join = || -> Result<()> {
        for f in split.faces {
            turn_seam(k, &mut trial, f, split.turned.clone())?;
        }
        p5::remove_topological_joins(k, &mut trial, &[split.edge], &split.ends)?;
        let survivor = split.faces.into_iter().find(|&f| trial.face(f).is_ok());
        let (true, Some(joined)) = (trial.edge(split.edge).is_err(), survivor) else {
            return Err(SolidError::Unsupported {
                operation: OP_JOIN,
                reason: "the two faces of a seam split do not join across it",
            });
        };
        join_split_ends(k, &mut trial, joined, &split.ends)
    };
    match join() {
        Ok(()) => {
            *b = trial;
            Ok(None)
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(cause) => Ok(Some(cause)),
    }
}

const OP_JOIN: &str = "topology::brep::seam_turn::join_on_copy";
