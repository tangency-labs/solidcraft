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
//! | [`store_exact_iso_edges`] | edges that are iso curves of a surface stored as those curves |
//! | [`turn_seam`] | the face's seam edges out, the turned surface in, its seam made   |
//! | [`join_split_ends`] | a face's vertices a seam split taken out, its edges joined   |
//! | [`join_across_seam`] | two faces a seam splits apart turned and joined into one    |
//! | [`seam_split`], [`SeamSplit`] | an edge between two such faces, and the turned surface |
//! | [`ruling_split`] | such an edge where neither face's own surface closes round the axis |
//! | [`turn_seam_away`] | a cylinder's seam turned opposite a point          |
//! | [`swept_ruling_split`] | such an edge at an end of both faces' own turns |
//! | [`turned_by`] | a surface turned about its placement's axis                         |
//! | [`sphere_placed`] | a sphere placed about another axis through its centre        |
//! | [`edges_arc`], [`covering_arc`] | the arc of angles edges cover round an axis   |
//! | [`edge_arcs`] | an edge's arcs, each under half a turn: its own, or its knot spans' |
//! | [`widest_gap`] | the widest gap arcs leave round the turn                         |
//!
//! Deviations: none (not a port). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::query::face::p1::surface_comparison_extent;
use crate::surface::sphere::Sphere;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::{p2, p3, p4, p5};
use crate::topology::edge::NotifyEnv;
use crate::topology::face::{p1 as face1, p3 as face3, p4 as face4};
use crate::topology::trimming_tools::fix_trim_loop_order;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "topology::brep::seam_turn::turn_seam";
const OP_JOIN: &str = "topology::brep::seam_turn::join_across_seam";

/// A full turn, in radians.
const TURN: f64 = 2.0 * PI;

/// Store internal seam edges in the exact spline representation that the
/// B-rep record can carry. Both trims and all edge attributes are retained.
///
/// # Errors
/// The topology queries or exact iso-curve conversion can refuse.
pub fn store_exact_seam_curves(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    let mut seams = Vec::new();
    for e in b.edge_list().to_vec() {
        if matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::CrvOnSurf(_))
        ) && edge::faces(b, e, None)?.len() == 1
            && edge::is_seam(k, b, e)?
        {
            seams.push(e);
        }
    }
    if seams.is_empty() {
        return Ok(());
    }
    p3::edit_brep(k, b, |k, b, scope| {
        for e in seams {
            face1::store_imported_seam_curve(k, b, e, scope.env)?;
        }
        Ok(())
    })
}

/// Stores every edge left as a curve on a surface along a constant-u or constant-v line as that
/// iso curve, one the B-rep record can carry: an arc stays an arc, any other is a B-spline. Seam
/// insertion makes such edges: a seam with one face on both sides, and, where the seam runs right
/// across a face and divides it, an edge between two faces of one surface
/// ([`face1::split_at_seam`]). The points of the edge, its interval, its trims and its attributes
/// stay as they are.
///
/// An edge with no such form (its net's bound past the edge's tolerance), whose form cannot be
/// made, or whose trims do not come back from it ([`trims_come_back`]), keeps its curve. That is
/// tried and then put back ([`Brep::with_rollback`]): finding the form makes the trims an edge
/// lacks, and the repairs that follow a merge read whether a trim is there, so `b` is left edited
/// only for an edge that is stored. The edits
/// notify through `env`, or through a store of their own without one.
///
/// # Errors
/// A cancellation ([`SolidError::is_cancelled`]), those of the body's queries and those of the
/// replacement itself. No other failure to find a form refuses the body, which is as good
/// without one.
pub(crate) fn store_exact_iso_edges(
    k: &mut Kernel,
    b: &mut Brep,
    env: Option<&mut NotifyEnv<'_>>,
) -> Result<()> {
    let mut on_surface = Vec::new();
    for e in b.edge_list().to_vec() {
        let curve = b.edge(e)?.curve.as_ref();
        if matches!(curve.map(Curve::kind), Some(CurveKind::CrvOnSurf(_))) {
            on_surface.push(e);
        }
    }
    if on_surface.is_empty() {
        return Ok(());
    }
    let tried = b.with_rollback(
        |trial| {
            let mut forms = Vec::new();
            for e in on_surface {
                match iso_form_that_holds(k, trial, e) {
                    Ok(Some(form)) => forms.push((e, form)),
                    Err(err) if err.is_cancelled() => return Err(err),
                    Ok(None) | Err(_) => {}
                }
            }
            Ok(forms)
        },
        |_| false,
    );
    let forms = match tried {
        Ok(forms) => forms,
        Err(err) if err.is_cancelled() => return Err(err),
        // a body that cannot be put back is not tried on
        Err(_) => return Ok(()),
    };
    if forms.is_empty() {
        return Ok(());
    }
    let store = |b: &mut Brep, env: &mut NotifyEnv<'_>| {
        forms
            .into_iter()
            .try_for_each(|(e, form)| face1::store_iso_form(b, e, form, env))
    };
    match env {
        Some(env) => store(b, env),
        None => p3::edit_brep(k, b, |_, b, scope| store(b, scope.env)),
    }
}

/// The form [`store_exact_iso_edges`] gives edge `e` of `trial`, tried on it: `None` for an edge
/// that has none or whose trims do not come back. `trial` is left edited, for the caller to put back.
///
/// # Errors
/// Those of the form ([`face1::exact_iso_form`]), of storing it and of the trims.
fn iso_form_that_holds(k: &Kernel, trial: &mut Brep, e: EdgeId) -> Result<Option<face1::IsoForm>> {
    let tolerance = edge::tolerance(trial, e)?;
    let Some(form) = face1::exact_iso_form(k, trial, e, tolerance, true)? else {
        return Ok(None);
    };
    let mut state = p2::ArenaNotifyState::default();
    face1::store_iso_form(trial, e, form.clone(), &mut state.env(None))?;
    Ok(trims_come_back(k, trial, e, &form.trims)?.then_some(form))
}

/// Whether the UV trims of `e`, made afresh from its curve, run where `trims` do: on the same
/// side of the seam and over the same stretch, to a thousandth of the face's domain. The body's
/// trims are made again whenever a face is rebuilt, and a seam whose trims then change sides
/// leaves the face's outline open. Nothing is edited.
///
/// # Errors
/// A cancellation, and those of the body's queries and of the trims' evaluation.
fn trims_come_back(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    trims: &[(crate::topology::EdgeuseId, Curve)],
) -> Result<bool> {
    let interval = b.edge(e)?.interval;
    for (eu, trim) in trims {
        let Some(f) = crate::topology::edgeuse::p1::face(b, *eu)? else {
            continue;
        };
        let domain = b.face(f)?.uv_domain;
        let made = match crate::topology::edgeuse::p3::create_uv_trim_curve(k, b, *eu, false, None)
        {
            Ok(made) => made.curve,
            Err(err) if err.is_cancelled() => return Err(err),
            Err(_) => return Ok(false),
        };
        // (inside the edge: at a pole, its end, any u is the pole's)
        for at in [0.25, 0.5, 0.75] {
            let t = interval.evaluate(at);
            let off = made.evaluate_point(k, t)? - trim.evaluate_point(k, t)?;
            let near = |off: f64, length: f64| {
                (off.abs()).partial_cmp(&(1e-3 * length)) == Some(core::cmp::Ordering::Less)
            };
            if !near(off.x, domain.u_interval().length())
                || !near(off.y, domain.v_interval().length())
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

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
///    curve objects with their own parameters. One that no edge ends at any more (a pole of a
///    sphere placed about another axis) is deleted;
/// 5. the face's UV trim curves are made again on the turned parameterisation
///    ([`face3::create_uv_trim_curves_notified`]), and where a vertex was deleted, the face's
///    loops put in order again ([`fix_trim_loop_order`]): the old seam was the outer one;
/// 6. a seam edge between two faces, where the new seam divides the face, is given its iso curve
///    exactly too ([`store_exact_iso_edges`]).
///
/// The face keeps its id and its attributes. The caller answers for `turned` being `f`'s
/// surface turned, or, for a sphere, the same sphere placed about another axis through its
/// centre and facing the same way (the local operation's `clear_sphere_poles`, which moves
/// the poles off a moved plane's rim): the same point set either way. A face with no seam
/// edge is given the surface and its seam all the same.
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
                b.edge(e)?.curve.as_ref().map(Curve::kind),
                Some(CurveKind::CrvOnSurf(_))
            );
            if on_surface && edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                face1::store_imported_seam_curve(k, b, e, scope.env)?;
            }
        }
        // a sphere placed about another axis leaves the old seam's ends, its poles, in the middle
        // of the face where that seam met no other edge: they mark nothing now
        let mut left_alone = false;
        for &v in &ends {
            if b.vertex_list().contains(&v) && vertex::edges(b, v, None)?.is_empty() {
                p4::delete_vertex(k, b, &mut p4::DeleteEnv::from_notify(scope.env), v)?;
                left_alone = true;
            }
        }
        join_at(k, b, scope.env, &ends)?;
        face1::remove_uv_trim_curves_with_notifications(b, f, scope.env)?;
        face3::create_uv_trim_curves_notified(k, b, f, true, None, Some(&mut *scope.env))?;
        if left_alone {
            // that seam was the face's outer loop, every other loop a hole in it: the loop the
            // new seam runs into is the outer one now
            fix_trim_loop_order(k, b, f)?;
        }
        // a seam that runs right across the face divides it: the edge lies between two faces
        // then, and the loop above left it a curve on the surface, which a record only fits
        store_exact_iso_edges(k, b, Some(&mut *scope.env))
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
        if !g1 || at_a_pole(k, b, v, &fa)? || crease_closes_at(k, b, v, &fa, [*a, *z])? {
            continue;
        }
        p5::delete_topological_vertex_joining(k, b, true, Some(v), None, Some(&mut *env))?;
    }
    Ok(())
}

/// Not upstream: whether the two `faces` touch at vertex `v` (their normals there within the
/// kernel's angular tolerance of one line) while the `edges` between them through `v` are
/// creases, not smooth edges: two tubes mitred are tangent where the mitre's ellipse crosses
/// the plane of their axes, its convex half meeting its concave half there. The vertex stays:
/// the two halves are two edges, each a blend takes on its own, though their curves run on
/// into each other. A smooth edge (faces tangent all along it, a round's side split by a seam)
/// is joined as before. No where a normal cannot be found.
fn crease_closes_at(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    faces: &[FaceId],
    edges: [EdgeId; 2],
) -> Result<bool> {
    let [f0, f1] = *faces else {
        return Ok(false);
    };
    let mut normals = Vec::with_capacity(2);
    for f in [f0, f1] {
        let Some(vu) = vertex::vertexuse_of_face(b, v, Some(f))? else {
            return Ok(false);
        };
        let uv = crate::topology::vertexuse::compute_uv_point(k, b, vu, true)?;
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        let (_, su, sv) = surface.evaluate_1st_derivatives(k, uv, true, true)?;
        let Ok(n) = su.cross(sv).unitize() else {
            return Ok(false);
        };
        normals.push(n);
    }
    let [n0, n1] = normals.as_slice() else {
        return Ok(false);
    };
    let sine = det::sin(k.tolerances.ang_tol_deg.to_radians());
    if n0.cross(*n1).length() > sine {
        return Ok(false);
    }
    for e in edges {
        if edge::is_tangent_edge(k, b, e, k.tolerances.ang_tol_deg, false)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream: whether vertex `v` lies on a pole of the surface of one of `faces`. A face's
/// pole must be marked by a vertex, so the vertex stays even where the two edges through it
/// are one curve (a half sphere's rim meridian through its pole, the cap's two faces joined
/// across the seam that ended there).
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

/// Faces `faces` of `b`, two faces on one closed surface that its seam splits apart across
/// edge `e` (its vertices `ends`), joined into one face in place: both given the surface
/// `turned`, theirs turned about its axis so that its seam crosses neither ([`turn_seam`]),
/// `e` taken out and the faces merged ([`p5::remove_topological_joins`], which takes out only
/// a join that needs no tolerance to grow), and `ends` taken out where they split one curve of
/// the joined face's boundary ([`join_split_ends`]). The joined face, one of `faces`.
///
/// # Errors
/// [`SolidError::Unsupported`] where the faces do not join across `e`; those of the turns,
/// the merge and the joins. On an error the body is left as the failing step left it: the
/// caller works on a copy.
pub fn join_across_seam(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    faces: [FaceId; 2],
    ends: [VertexId; 2],
    turned: &Surface,
) -> Result<FaceId> {
    for f in faces {
        turn_seam(k, b, f, turned.clone())?;
    }
    p5::remove_topological_joins(k, b, &[e], &ends)?;
    let survivor = faces.into_iter().find(|&f| b.face(f).is_ok());
    let (true, Some(joined)) = (b.edge(e).is_err(), survivor) else {
        return Err(SolidError::Unsupported {
            operation: OP_JOIN,
            reason: "the two faces of a seam split do not join across it",
        });
    };
    join_split_ends(k, b, joined, &ends)?;
    Ok(joined)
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

/// Two faces of a body on one closed cone or cylinder that its seam splits apart, neither
/// wrapping it ([`seam_split`]): the edge between them, its two vertices, and the surface
/// the two faces are given, turned so that its seam lies in the middle of the widest gap
/// they leave round the axis.
#[derive(Debug, Clone)]
pub struct SeamSplit {
    /// The edge between the two faces, on the seam.
    pub edge: EdgeId,
    /// The two faces, on one surface.
    pub faces: [FaceId; 2],
    /// The edge's two vertices.
    pub ends: [VertexId; 2],
    /// The surface the two faces are on.
    pub was: Surface,
    /// That surface turned about its axis, its seam in the middle of the widest gap.
    pub turned: Surface,
}

/// Validated pair of cone/cylinder faces sharing a seam-ruling edge.
struct ConeSeamPair {
    faces: [FaceId; 2],
    ends: [VertexId; 2],
    surface: Surface,
    position: Axis2Placement,
    seam: f64,
}

/// Shared validation for [`seam_split`] and [`wrapping_cone_seam_split`]: checks that `e` lies
/// between two distinct faces `[f, g]` (neither in `open`) on one closed 360-degree cone or
/// cylinder, with distinct endpoints `[s, z]` both on the seam ruling.
fn cone_seam_split_pair(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    open: &[FaceId],
) -> Result<Option<ConeSeamPair>> {
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    if f == g || open.contains(&f) || open.contains(&g) {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(None);
    };
    let rev = cone.rev();
    let domain = rev.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    match b.face(g)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Cone(other)) if other.approx_eq(cone) => {}
        _ => return Ok(None),
    }
    let position = *rev.position();
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    // the seam's ruling: u at the start of the domain, in degrees from the X axis
    let seam = (domain.min() * (PI / 180.0)).rem_euclid(TURN);
    let (sin, cos) = det::sin_cos(seam);
    let ruling = position.x_axis() * cos + position.y_axis() * sin;
    let across = position.z_axis().cross(ruling);
    for v in [s, z] {
        let d = b.vertex(v)?.point - position.origin();
        let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        if d.dot(ruling) <= within || d.dot(across).abs() > within {
            return Ok(None);
        }
    }
    Ok(Some(ConeSeamPair {
        faces: [f, g],
        ends: [s, z],
        surface,
        position,
        seam,
    }))
}

/// Edge `e` of `b` as a seam split: an edge between two faces, neither of them `open`, on
/// one closed cone or cylinder (the second face's surface the first's within the cones'
/// tolerance), each bounded without a seam edge of its own (neither wraps the axis), the
/// edge's two vertices on the first surface's seam ruling (within their tolerances), and
/// the two faces' edges, each enclosed by its control points as an inner loop's are,
/// leaving a gap round the axis. `None` for any other edge: that is not a failure.
///
/// Such a split is the surface's parameterisation, not a feature of the body (#2864): a face that
/// crosses its surface's seam is split there. One piece can be a sliver beside the seam
/// whose offset is empty, the other piece's offset running on past it, which the offset
/// does not take out.
///
/// # Errors
///
/// Those of the queries of the edge, its faces, their surfaces, edges and vertices, of the
/// edges' trimmed B-splines, and of placing the turned surface.
pub fn seam_split(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    open: &[FaceId],
) -> Result<Option<SeamSplit>> {
    let Some(ConeSeamPair {
        faces: [f, g],
        ends: [s, z],
        surface,
        position,
        seam,
    }) = cone_seam_split_pair(k, b, e, open)?
    else {
        return Ok(None);
    };
    let Some(gap) = gap_beside(k, b, &position, [f, g])? else {
        return Ok(None);
    };
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(TURN);
    Ok(Some(SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned: turned_by(k, &surface, &position, by)?,
        was: surface,
    }))
}

/// The widest gap (start, width) that the edges of `faces` leave round `position`'s axis, each
/// edge enclosed by its arcs ([`edge_arcs`]); `None` where a face has a seam edge of its own (it
/// wraps the axis), an edge is not enclosed, or no gap is left.
fn gap_beside(
    k: &Kernel,
    b: &mut Brep,
    position: &Axis2Placement,
    faces: [FaceId; 2],
) -> Result<Option<(f64, f64)>> {
    let mut windows = Vec::new();
    for face in faces {
        for fe in face4::edges(b, face, None, false, None)? {
            if edge::faces(b, fe, None)?.as_slice() == [face] && edge::is_seam(k, b, fe)? {
                return Ok(None);
            }
            match edge_arcs(k, b, position, fe)? {
                Some(arcs) => windows.extend(arcs),
                None => return Ok(None),
            }
        }
    }
    Ok(widest_gap(&mut windows))
}

/// Edge `e` of `b` as a seam split ([`seam_split`]) of two faces that do not say so themselves
/// (solidcraft#27815): a straight edge, the only one between two faces, neither of them `open`,
/// on one cone or cylinder, along one of its rulings. A body read back from a file has such
/// faces where a seam split them: each comes with the quarters of the surface it covers, its
/// angles measured from the first of them, so neither face's surface closes round the axis and
/// the two are not equal as parameterised, though they are one surface.
///
/// One surface means: axes along one line the same way, and radii equal at both ends of the two
/// faces' box ([`Surface::same_analytic_surface`]), within the kernel's zone tolerance, with one
/// side out. `was` is that surface closed round its axis, as high as the two faces' together, its
/// seam on `e`: the surface both faces had before the seam split them. `None` for any other
/// edge: that is not a failure.
///
/// # Errors
///
/// As [`seam_split`].
pub fn ruling_split(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    open: &[FaceId],
) -> Result<Option<SeamSplit>> {
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    if f == g || open.contains(&f) || open.contains(&g) {
        return Ok(None);
    }
    let straight = edge::curve(b, e)?.map(Curve::kind);
    if !matches!(straight, Some(CurveKind::Line(_))) {
        return Ok(None);
    }
    for fe in face4::edges(b, f, None, false, None)? {
        if fe != e && edge::faces(b, fe, None)?.contains(&g) {
            return Ok(None);
        }
    }
    let (Some(surface), Some(other)) = (b.face(f)?.surface.as_ref(), b.face(g)?.surface.as_ref())
    else {
        return Ok(None);
    };
    let (SurfaceKind::Cone(cone), SurfaceKind::Cone(next)) = (surface.kind(), other.kind()) else {
        return Ok(None);
    };
    let (position, at) = (*cone.rev().position(), *next.rev().position());
    let axis = position.z_axis();
    let one_side = cone.inside_out() == next.inside_out()
        && cone.base_radius() > 0.0
        && next.base_radius() > 0.0
        && axis.dot(at.z_axis()) > 0.0;
    if !one_side {
        return Ok(None);
    }
    let (_, region) = surface_comparison_extent(k, b, f, b, g)?;
    let within = k.tolerances.zone_tol_3d;
    if surface.same_analytic_surface(other, within, &region) != Some(true) {
        return Ok(None);
    }
    // the heights both faces' surfaces reach, from the first's origin
    let up = (at.origin() - position.origin()).dot(axis);
    let own = cone.rev().anal_uv_domain.v_interval();
    let theirs = next.rev().anal_uv_domain.v_interval();
    let heights = [
        own.min().min(theirs.min() + up),
        own.max().max(theirs.max() + up),
    ];
    let mut closed = (**cone).clone();
    // the edge's ruling, from either end
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    let Some(seam) = angle_about(&position, vertex::point(b, s)?) else {
        return Ok(None);
    };
    let (sin, cos) = det::sin_cos(seam);
    let ruling = position.x_axis() * cos + position.y_axis() * sin;
    let d = vertex::point(b, z)? - position.origin();
    let within = vertex::tolerance(b, z)?.max(within);
    if d.dot(ruling) <= within || d.dot(axis.cross(ruling)).abs() > within {
        return Ok(None);
    }
    let Some(gap) = gap_beside(k, b, &position, [f, g])? else {
        return Ok(None);
    };
    let placed = Axis2Placement::new(position.origin(), ruling, axis.cross(ruling));
    closed.transform(k, &Axis2Placement::from_to(&position, &placed), None)?;
    closed.adjust_step_uv_domain(
        k,
        &Extent2d::from_bounds(0.0, heights[0], 360.0, heights[1]),
    )?;
    let was = Surface::from(closed);
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(TURN);
    Ok(Some(SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned: turned_by(k, &was, &placed, by)?,
        was,
    }))
}

/// [`ruling_split`] of two faces as a reader of a file leaves a wall it was split in (#32012): at
/// least one has less than the whole turn for a surface, and the edge lies at an end of both
/// turns. `None` for any other edge, so for a split of two faces that each have the whole turn:
/// a body built here has those, and [`seam_split`] says which of them are to be joined.
///
/// # Errors
///
/// As [`ruling_split`].
pub fn swept_ruling_split(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<SeamSplit>> {
    let faces = edge::faces(b, e, None)?;
    let (&[f, g], (Some(s), Some(z))) = (faces.as_slice(), edge::start_end_vertices(b, e)?) else {
        return Ok(None);
    };
    let mut part = false;
    for face in [f, g] {
        let Some(SurfaceKind::Cone(cone)) = b.face(face)?.surface.as_ref().map(Surface::kind)
        else {
            return Ok(None);
        };
        let turn = cone.rev().anal_uv_domain.u_interval();
        part |= turn.length() < 360.0;
        let position = cone.rev().position();
        for v in [s, z] {
            let d = vertex::point(b, v)? - position.origin();
            let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
            let at_an_end = [turn.min(), turn.max()].into_iter().any(|end| {
                let (sin, cos) = det::sin_cos(end.to_radians());
                let ruling = position.x_axis() * cos + position.y_axis() * sin;
                d.dot(ruling) > within && d.dot(position.z_axis().cross(ruling)).abs() <= within
            });
            if !at_an_end {
                return Ok(None);
            }
        }
    }
    if !part {
        return Ok(None);
    }
    ruling_split(k, b, e, &[])
}

/// Closed 360-degree cone or cylinder `surface` turned about its axis so its seam lies in the
/// middle of the widest angular gap between all vertices of `faces` (and the old seam angle),
/// placing the new seam maximally far from every existing vertex and corner when the faces or
/// chain wrap the full turn and leave no empty angular gap around the axis.
///
/// # Errors
/// Those of walking the faces' edges and placing the turned surface.
pub fn cone_seam_in_vertex_gap(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    surface: &Surface,
) -> Result<Option<Surface>> {
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(None);
    };
    let rev = cone.rev();
    let domain = rev.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    let position = *rev.position();
    let seam = (domain.min() * (PI / 180.0)).rem_euclid(TURN);
    let mut windows = vec![(seam, 0.0)];
    for &face in faces {
        for fe in face4::edges(b, face, None, false, None)? {
            let (s, z) = edge::start_end_vertices(b, fe)?;
            for v in [s, z].into_iter().flatten() {
                if let Some(a) = angle_about(&position, vertex::point(b, v)?) {
                    windows.push((a, 0.0));
                }
            }
        }
    }
    let Some(gap) = widest_gap(&mut windows) else {
        return Ok(None);
    };
    let min_gap = 2.0 * (k.tolerances.ang_tol_deg * (PI / 180.0));
    if gap.1 <= min_gap {
        return Ok(None);
    }
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(TURN);
    Ok(Some(turned_by(k, surface, &position, by)?))
}

/// Edge `e` of `b` as a seam split between two faces on one closed 360-degree cone or cylinder
/// that together wrap the full turn (so [`seam_split`] finds no empty gap around the axis, e.g.
/// a cylinder split across its seam by a one-turn helical slot). Requires `e` to be the sole
/// edge shared by the two faces so joining across `e` merges them cleanly into one face, and
/// turns the surface into the widest angular gap between the two faces' vertices
/// ([`cone_seam_in_vertex_gap`]).
///
/// # Errors
/// Those of the topology walks and placing the turned surface.
pub fn wrapping_cone_seam_split(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<SeamSplit>> {
    let Some(ConeSeamPair {
        faces: [f, g],
        ends: [s, z],
        surface,
        ..
    }) = cone_seam_split_pair(k, b, e, &[])?
    else {
        return Ok(None);
    };
    for fe in face4::edges(b, f, None, false, None)? {
        if fe == e {
            continue;
        }
        let on = edge::faces(b, fe, None)?;
        if on.contains(&f) && on.contains(&g) {
            return Ok(None);
        }
    }
    let Some(turned) = cone_seam_in_vertex_gap(k, b, &[f, g], &surface)? else {
        return Ok(None);
    };
    Ok(Some(SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned,
        was: surface,
    }))
}

/// The arcs (start, width) round `position`'s axis that together hold edge `e`, each under
/// half a turn: the arc of the whole edge ([`edges_arc`]) where that is under half a turn, and
/// otherwise one arc for each knot span of the edge's trimmed B-spline, the shortest that holds
/// the span's own control points. A span lies in the convex hull of its degree + 1 control
/// points; a hull seen from the axis under less than half a turn does not hold the axis, so
/// its arc holds the span. The rim of a cylinder that a flat cuts is such an edge: an arc of
/// more than half a turn, whose control points' shortest arc may be the wrong way round.
/// `None` where the edge is not enclosed: it has no trimmed B-spline or a weight that is not
/// positive, a control point is on the axis, or a span's control points cover half a turn or
/// more.
///
/// # Errors
///
/// Those of the edge's queries and trimmed B-spline.
pub fn edge_arcs(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    e: EdgeId,
) -> Result<Option<Vec<(f64, f64)>>> {
    let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(None);
    };
    let CurveKind::BSpline(c) = curve.kind() else {
        return Ok(None);
    };
    let (points, weights) = c.control_polygon()?;
    if c.is_rational()? && weights.iter().any(|w| w.is_nan() || *w <= 0.0) {
        return Ok(None);
    }
    let mut angles = Vec::new();
    for &p in &points {
        let Some(a) = angle_about(position, p) else {
            return Ok(None);
        };
        angles.push(a);
    }
    if let Some(whole) = covering_arc(&mut angles.clone()) {
        if whole.1 < PI {
            return Ok(Some(vec![whole]));
        }
    }
    // span `i` of the knot vector (knots `i` and `i + 1` apart) has control points
    // `i - degree ..= i`
    let degree = c.degree()?;
    let (unique, multiplicities) = c.knots(None)?;
    let mut arcs = Vec::new();
    let mut last = 0_usize;
    for (at, m) in multiplicities.iter().enumerate() {
        last = last.saturating_add(*m);
        if at + 1 >= unique.len() {
            break;
        }
        let Some(i) = last.checked_sub(1) else {
            return Ok(None);
        };
        let Some(first) = i.checked_sub(degree) else {
            return Ok(None);
        };
        let Some(own) = angles.get(first..=i) else {
            return Ok(None);
        };
        match covering_arc(&mut own.to_vec()) {
            Some(w) if w.1 < PI => arcs.push(w),
            _ => return Ok(None),
        }
    }
    if arcs.is_empty() {
        return Ok(None);
    }
    Ok(Some(arcs))
}

/// Not upstream (solidcraft#20980): edge `e` of `b` as a seam split on a sphere, as
/// [`seam_split`] reads one on a cone: an edge between two faces, neither of them `open`, on one
/// closed sphere (the second face's sphere the first's, its centre and radius within the body's
/// tolerance, the same way out), each bounded without a seam edge of its own, the edge's two
/// vertices on the seam's meridian half-plane (a vertex at a pole, on the axis, included), and
/// the two faces' edges leaving a gap round the axis. A pole is where every meridian meets: an
/// edge's control points on the axis hold no angle ([`edges_arc_off_axis`]). A half sphere's cap
/// left as two faces split along its seam meridian from its rim to its pole is such a split.
/// `None` for any other edge: that is not a failure.
///
/// # Errors
///
/// As [`seam_split`].
pub fn sphere_seam_split(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    open: &[FaceId],
) -> Result<Option<SeamSplit>> {
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    if f == g || open.contains(&f) || open.contains(&g) {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let domain = sphere.base.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    let position = *sphere.base.position();
    let within = b.tolerance();
    match b.face(g)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Sphere(other))
            if (other.base.position().origin() - position.origin()).length() <= within
                && (other.radius - sphere.radius).abs() <= within
                && other.inside_out() == sphere.inside_out() => {}
        _ => return Ok(None),
    }
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    // the seam's meridian half-plane: u at the start of the domain, in degrees from the X axis
    let seam = domain.min().to_radians();
    let (sin, cos) = det::sin_cos(seam);
    let ruling = position.x_axis() * cos + position.y_axis() * sin;
    let across = position.z_axis().cross(ruling);
    for v in [s, z] {
        let d = b.vertex(v)?.point - position.origin();
        let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        let off_axis = det::hypot(d.dot(position.x_axis()), d.dot(position.y_axis()));
        if off_axis > within && (d.dot(ruling) <= within || d.dot(across).abs() > within) {
            return Ok(None);
        }
    }
    let mut windows = Vec::new();
    for face in [f, g] {
        for fe in face4::edges(b, face, None, false, None)? {
            if edge::faces(b, fe, None)?.as_slice() == [face] && edge::is_seam(k, b, fe)? {
                return Ok(None);
            }
            match edges_arc_off_axis(k, b, &position, &[fe])? {
                Some(w) if w.1 < PI => windows.push(w),
                _ => return Ok(None),
            }
        }
    }
    let Some(gap) = widest_gap(&mut windows) else {
        return Ok(None);
    };
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(TURN);
    Ok(Some(SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned: turned_by(k, &surface, &position, by)?,
        was: surface,
    }))
}

/// Not upstream: [`edges_arc`] of edges on a sphere, whose control points on the axis (a pole,
/// where every meridian meets) hold no angle and are left out. `None` where an edge has no
/// trimmed B-spline or a weight that is not positive, or where every control point is on the
/// axis.
///
/// # Errors
///
/// As [`edges_arc`].
pub fn edges_arc_off_axis(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    edges: &[EdgeId],
) -> Result<Option<(f64, f64)>> {
    let mut angles = Vec::new();
    for &e in edges {
        let Some(points) = control_points(k, b, e)? else {
            return Ok(None);
        };
        angles.extend(points.into_iter().filter_map(|p| angle_about(position, p)));
    }
    Ok(covering_arc(&mut angles))
}

/// `surface`, placed by `position`, turned about its axis by `by` radians.
///
/// # Errors
///
/// Those of placing the surface.
pub fn turned_by(
    k: &Kernel,
    surface: &Surface,
    position: &Axis2Placement,
    by: f64,
) -> Result<Surface> {
    let (sin, cos) = det::sin_cos(by);
    let x = position.x_axis() * cos + position.y_axis() * sin;
    let turned = Axis2Placement::new(position.origin(), x, position.z_axis().cross(x));
    let mut placed = surface.clone();
    placed.transform(k, &Axis2Placement::from_to(position, &turned), None)?;
    Ok(placed)
}

/// `sphere` with its x and y axes along `x` and `y` (unit, square to each other), about the
/// same centre and facing the same way: the same point set, its poles and its seam elsewhere.
///
/// # Errors
///
/// Those of making the sphere.
pub fn sphere_placed(k: &Kernel, sphere: &Sphere, x: Vec3, y: Vec3) -> Result<Surface> {
    // its normal points out exactly when the flags agree (`Sphere::evaluate_normal`), and the
    // canonical sphere does not swap
    let inside_out = sphere.base.swap_uv() != sphere.inside_out();
    let radius = sphere.radius();
    let signed = if inside_out { -radius } else { radius };
    let at = Axis2Placement::new(sphere.base.position().origin(), x, y);
    Ok(Surface::from(Sphere::create_canonical(k, &at, signed)?))
}

/// Face `f` of `b`, on a cylinder, with its seam turned to the ruling opposite `from`
/// ([`turn_seam`]), so that what is drawn round `from` does not cross it. Whether it was turned:
/// not where the face lies on no cylinder or `from` is on the axis.
///
/// # Errors
///
/// Those of placing the surface and of [`turn_seam`].
pub fn turn_seam_away(k: &mut Kernel, b: &mut Brep, f: FaceId, from: Point3) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(false);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(false);
    };
    if !cone.is_cylinder() {
        return Ok(false);
    }
    let position = *cone.rev().position();
    let Some(at) = angle_about(&position, from) else {
        return Ok(false);
    };
    let turned = turned_by(k, &surface, &position, at + PI)?;
    turn_seam(k, b, f, turned)?;
    Ok(true)
}

/// The shortest arc (start, width) round `position`'s axis that holds the angles of the edges
/// `edges` (their trimmed B-splines' control points, whose convex hulls hold the curves), or
/// `None` where they are not enclosed: an edge without a trimmed B-spline or with a weight
/// that is not positive, or a control point on the axis.
///
/// # Errors
///
/// Those of the edges' queries and trimmed B-splines.
pub fn edges_arc(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    edges: &[EdgeId],
) -> Result<Option<(f64, f64)>> {
    let mut angles = Vec::new();
    for &e in edges {
        let Some(points) = control_points(k, b, e)? else {
            return Ok(None);
        };
        for p in points {
            let Some(a) = angle_about(position, p) else {
                return Ok(None);
            };
            angles.push(a);
        }
    }
    Ok(covering_arc(&mut angles))
}

/// The Euclidean control points of edge `e`'s curve trimmed to the edge, `None` where it has
/// none or a weight that is not positive (no convex hull to enclose it).
pub fn control_points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Vec<Point3>>> {
    let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(None);
    };
    let CurveKind::BSpline(c) = curve.kind() else {
        return Ok(None);
    };
    let (points, weights) = c.control_polygon()?;
    if c.is_rational()? && weights.iter().any(|w| w.is_nan() || *w <= 0.0) {
        return Ok(None);
    }
    Ok(Some(points))
}

/// The angle of `p` about `position`'s Z axis from its X axis, in `[0, 2π)`; `None` for a
/// point within a millionth of a unit of the axis.
pub fn angle_about(position: &Axis2Placement, p: Point3) -> Option<f64> {
    let d = p - position.origin();
    let (x, y) = (d.dot(position.x_axis()), d.dot(position.y_axis()));
    if det::hypot(x, y) <= 1.0e-6 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(det::atan2(y, x).rem_euclid(TURN))
}

/// The shortest arc holding every angle of `angles` (sorted in place), as its start and
/// width; `None` for no angles.
pub fn covering_arc(angles: &mut [f64]) -> Option<(f64, f64)> {
    angles.sort_by(f64::total_cmp);
    let (first, last) = (*angles.first()?, *angles.last()?);
    // the widest gap between neighbours, the one round past the last angle included
    let (mut gap, mut after) = (first + TURN - last, last);
    for w in angles.windows(2) {
        if let [a, z] = w {
            if z - a > gap {
                gap = z - a;
                after = *a;
            }
        }
    }
    // the arc starts where the gap ends
    let start = (after + gap).rem_euclid(TURN);
    Some((start, TURN - gap))
}

/// The widest gap the arcs `windows` (start, width) leave round the turn, as its start and
/// width; `None` where they cover the turn or there are none.
pub fn widest_gap(windows: &mut [(f64, f64)]) -> Option<(f64, f64)> {
    windows.sort_by(|a, z| a.0.total_cmp(&z.0));
    let first = windows.first()?.0;
    // walk the arcs from the first start, a turn round: each gap is from the farthest
    // end reached so far to the next start, an arc that runs on past the turn reaching
    // into the walk's start
    let mut reach = windows.iter().fold(first, |r, &(s, w)| r.max(s + w - TURN));
    let mut best: Option<(f64, f64)> = None;
    let mut starts: Vec<(f64, f64)> = windows.to_vec();
    starts.push((first + TURN, 0.0));
    for (s, w) in starts {
        if s > reach && best.is_none_or(|b| s - reach > b.1) {
            best = Some((reach, s - reach));
        }
        reach = reach.max(s + w);
    }
    best.map(|(s, w)| (s.rem_euclid(TURN), w))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{covering_arc, widest_gap, TURN};

    /// The arc round three angles is the turn less the widest gap between them, from the
    /// angle after the gap; across the start of the turn it starts before it.
    #[test]
    fn the_covering_arc_skips_the_widest_gap() {
        let (s, w) = covering_arc(&mut [1.0, 1.5, 2.0]).unwrap();
        assert!(
            (s - 1.0).abs() < 1e-12 && (w - 1.0).abs() < 1e-12,
            "{s} {w}"
        );
        let (s, w) = covering_arc(&mut [0.1, TURN - 0.2]).unwrap();
        assert!(
            (s - (TURN - 0.2)).abs() < 1e-12 && (w - 0.3).abs() < 1e-12,
            "{s} {w}"
        );
    }

    /// Two arcs leave two gaps: the wider one is found, also when an arc runs past a turn;
    /// arcs that cover the turn leave none.
    #[test]
    fn the_widest_gap_between_arcs() {
        // [1, 1.5] and [3, 3.5] leave [1.5, 3] and [3.5, 1 + 2 pi]
        let (s, w) = widest_gap(&mut [(1.0, 0.5), (3.0, 0.5)]).unwrap();
        assert!(
            (s - 3.5).abs() < 1e-12 && (w - (TURN - 2.5)).abs() < 1e-12,
            "{s} {w}"
        );
        let (s, w) = widest_gap(&mut [(TURN - 0.5, 1.0), (2.0, 0.5)]).unwrap();
        assert!(
            (s - 2.5).abs() < 1e-12 && (w - (TURN - 3.0)).abs() < 1e-12,
            "{s} {w}"
        );
        assert!(widest_gap(&mut [(0.0, 4.0), (3.5, 3.0)]).is_none());
        // an arc from just under the turn on past its start covers what follows the start
        let (s, w) = widest_gap(&mut [(0.5, 0.1), (TURN - 0.1, 2.0)]).unwrap();
        assert!(
            (s - 1.9).abs() < 1e-12 && (w - (TURN - 2.0)).abs() < 1e-12,
            "{s} {w}"
        );
    }

    #[test]
    fn cone_seam_in_vertex_gap_places_seam_opposite_clustered_vertices() {
        use super::{cone_seam_in_vertex_gap, Surface, SurfaceKind};
        use crate::kernel::Kernel;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let cyl_face = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let surface = b.face(cyl_face).unwrap().surface.clone().unwrap();
        let turned = cone_seam_in_vertex_gap(&k, &b, &[cyl_face], &surface)
            .unwrap()
            .expect("cylinder with vertices only on seam must turn by pi");
        let SurfaceKind::Cone(old_c) = surface.kind() else {
            panic!("expected cone");
        };
        let SurfaceKind::Cone(new_c) = turned.kind() else {
            panic!("expected cone");
        };
        let dot = old_c
            .rev()
            .position()
            .x_axis()
            .dot(new_c.rev().position().x_axis());
        assert!(
            (dot + 1.0).abs() < 1e-12,
            "seam must rotate by pi opposite the seam vertices, got dot={dot}"
        );

        let plane_face = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Plane(_))
                )
            })
            .unwrap();
        let plane_surf = b.face(plane_face).unwrap().surface.clone().unwrap();
        assert!(
            cone_seam_in_vertex_gap(&k, &b, &[plane_face], &plane_surf)
                .unwrap()
                .is_none(),
            "non-cone surface must return None"
        );
    }
}
