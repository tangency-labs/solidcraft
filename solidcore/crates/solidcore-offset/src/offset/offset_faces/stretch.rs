//! Not in the fork: a face translated with the rounds and corners that hang on it, as one
//! rigid piece (a stretch).
//!
//! Offset Face takes the rounds on a moved face off, moves the face and puts them back
//! ([`super::OffsetFacesExecutive::offset_faces`]). That cannot work where a round on the
//! face ends on a corner patch (a torus or a ball where it meets a round across the next
//! edge) that does not touch the face: the patch cannot be continued exactly, so the round
//! cannot come off. A block's side between rounded vertical edges, under a top rim rounded
//! all round, is such a face.
//!
//! When the face moves by a translation `t` (a plane offset along its normal, or a face
//! moved without a turn), every face reached from it across tangent edges whose surface the
//! translation changes (the rounds, the corner patches) is the cap; the faces round the cap
//! are the ring. When every ring face's surface is the same after the translation (a plane
//! along `t`, a cylinder whose axis is `t`), the translated cap is still tangent to the ring
//! where it was, and the body moved is the body with the cap translated and the ring grown
//! or cut back along `t`:
//! - each vertex, edge curve and surface of the cap moves by `t`;
//! - each edge between two ring faces that ends on the cap is a line along `t` (it lies on
//!   two surfaces that a translation along `t` keeps), and it grows or shrinks by `t` at that
//!   end; a ring face where one grows has its surface extended along `t` first, exactly;
//! - nothing else moves, and no surfaces are intersected.
//!
//! The topology is unchanged: every face, edge and vertex keeps its identity. The result is
//! checked a valid closed solid; a move that would carry the cap into other faces fails that
//! check.

use super::{face_across, face_edges};
use crate::blend::identify_fillet::{identify_fillet, IdentifyFilletOptions};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
use crate::topology::brep::validation::assert_valid;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The tangency the cap's flood crosses, in degrees (as the blends that follow are found).
const TANGENCY_TOL_DEG: f64 = super::TANGENCY_TOL_DEG;

/// What a stretch moves: found by [`plan`], applied by [`apply`].
#[derive(Debug)]
pub(super) struct Stretch {
    /// The translation.
    t: Vec3,
    /// The body's tolerance.
    tol: f64,
    /// The faces that move: the moved face first, then the faces reached from it across
    /// tangent edges whose surfaces the translation changes.
    cap: Vec<FaceId>,
    /// The faces beside the cap, each the same surface after the translation.
    ring: Vec<FaceId>,
    /// The ring faces that grow along `t`: those with an edge from the cap that lengthens.
    growing: Vec<FaceId>,
    /// The vertices of the cap's faces.
    vertices: Vec<VertexId>,
    /// The edges whose curves move: the edges of the cap's faces, and ring edges with both
    /// ends on the cap.
    moved_edges: Vec<EdgeId>,
    /// The edges between two ring faces with one end on the cap, the other end staying.
    runners: Vec<EdgeId>,
}

/// The stretch that translates the face `face` by `t` with the faces hanging on it, or `None`
/// where none applies: no face hangs on it, a face beside the cap changes under the
/// translation, an edge from the cap between two ring faces is no line along `t`, or one
/// would shrink to nothing or turn over.
///
/// # Errors
///
/// Those of the topology and geometry queries.
pub(super) fn plan(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    t: Vec3,
    tol: f64,
) -> Result<Option<Stretch>> {
    let Ok(along) = t.unitize() else {
        return Ok(None);
    };
    let Ok(motion) = FaceMotion::new(t, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0) else {
        return Ok(None);
    };
    // whether a face's surface changes under the translation (`None`: not decided)
    let changes = |b: &Brep, f: FaceId| -> Result<Option<bool>> {
        match transformed_face_surface(k, b, f, &motion) {
            Ok(moved) => Ok(Some(moved.is_some())),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    if changes(b, face)? != Some(true) {
        return Ok(None);
    }

    // the cap: from the face across tangent edges, to faces that change
    let mut cap = vec![face];
    let mut i = 0;
    while let Some(&f) = cap.get(i) {
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                continue;
            };
            if cap.contains(&g) || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                continue;
            }
            match changes(b, g)? {
                // only a round or a corner patch hangs on the face: any other face the move
                // changes (a ball's sphere beside its rounded flat) stays where it is, so no
                // stretch moves it (#22811)
                Some(true) if hangs_on(k, b, g, tol)? => cap.push(g),
                Some(false) => {}
                Some(true) | None => return Ok(None),
            }
        }
        i += 1;
    }
    // a face alone is the local operation's
    if cap.len() < 2 {
        return Ok(None);
    }
    // the ring: every face beside the cap, each the same after the translation
    let mut ring = Vec::new();
    let mut moved_edges = Vec::new();
    for &f in &cap {
        for e in face_edges(b, f)? {
            if !moved_edges.contains(&e) {
                moved_edges.push(e);
            }
            let Some(g) = face_across(b, e, f)? else {
                // a seam of the cap's own face: no neighbour
                if edge::faces(b, e, None)?.iter().all(|&x| x == f) {
                    continue;
                }
                return Ok(None);
            };
            if cap.contains(&g) || ring.contains(&g) {
                continue;
            }
            if changes(b, g)? != Some(false) {
                return Ok(None);
            }
            ring.push(g);
        }
    }
    // a cap with nothing round it would be the whole body moved
    if ring.is_empty() {
        return Ok(None);
    }
    let mut vertices = Vec::new();
    for &f in &cap {
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            if !vertices.contains(&v) {
                vertices.push(v);
            }
        }
    }
    // the edges from the cap between two ring faces: lines along `t`, one end staying
    let mut runners = Vec::new();
    let mut growing = Vec::new();
    for &f in &ring {
        for e in face_edges(b, f)? {
            if moved_edges.contains(&e) {
                continue;
            }
            let (Some(s), Some(u)) = edge::start_end_vertices(b, e)? else {
                return Ok(None);
            };
            let (s_on, u_on) = (vertices.contains(&s), vertices.contains(&u));
            if !(s_on || u_on) {
                continue;
            }
            if s_on && u_on {
                // both ends move: the whole edge moves with them
                moved_edges.push(e);
                continue;
            }
            if !runners.contains(&e) {
                let Some(curve) = b.edge(e)?.curve.as_ref() else {
                    return Ok(None);
                };
                if !curve.is_linear(k, tol, false)?.linear {
                    return Ok(None);
                }
            }
            let (ps, pu) = (vertex::point(b, s)?, vertex::point(b, u)?);
            let chord = pu - ps;
            // along `t`: no part of the chord across it
            if chord.cross(along).length() > tol {
                return Ok(None);
            }
            // the end on the cap moves by `t`; the edge keeps its direction and a length
            let (ps2, pu2) = if s_on { (ps + t, pu) } else { (ps, pu + t) };
            let after = pu2 - ps2;
            if after.dot(chord) <= 0.0 || after.length() <= 10.0 * tol {
                return Ok(None);
            }
            if after.length() > chord.length() && !growing.contains(&f) {
                growing.push(f);
            }
            if !runners.contains(&e) {
                runners.push(e);
            }
        }
    }
    Ok(Some(Stretch {
        t,
        tol,
        cap,
        ring,
        growing,
        vertices,
        moved_edges,
        runners,
    }))
}

/// Whether the face `g` can hang on a moved face: a round (a constant or variable round
/// between two faces, [`identify_fillet`]), or a corner patch where rounds meet (every edge
/// tangent, at least three, at least two of its neighbours rounds).
///
/// # Errors
///
/// Those of the topology queries and of the round's recognition.
fn hangs_on(k: &Kernel, b: &mut Brep, g: FaceId, tol: f64) -> Result<bool> {
    let options = IdentifyFilletOptions {
        tol_3d: tol,
        tangency_tol_deg: TANGENCY_TOL_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: false,
    };
    if identify_fillet(k, b, g, &options)?.is_fillet {
        return Ok(true);
    }
    let edges = face_edges(b, g)?;
    if edges.len() < 3 {
        return Ok(false);
    }
    let mut rounds = 0;
    for e in edges {
        if !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            return Ok(false);
        }
        let Some(h) = face_across(b, e, g)? else {
            return Ok(false);
        };
        if identify_fillet(k, b, h, &options)?.is_fillet {
            rounds += 1;
        }
    }
    Ok(rounds >= 2)
}

/// `stretch` applied to `b`: the ring faces that grow extended along `t`, the cap moved, the
/// runners grown or cut back, the trims of the cap and the ring made again, and the result
/// checked a valid closed solid. Returns whether it was; on `false` or an error the B-rep is
/// half edited: run it under [`Brep::with_rollback`].
///
/// # Errors
///
/// Those of the geometry transforms, the extensions, the trims and the validity check.
pub(super) fn apply(k: &mut Kernel, b: &mut Brep, stretch: &Stretch) -> Result<bool> {
    for &f in &stretch.growing {
        if !grow_along(k, b, f, stretch)? {
            return Ok(false);
        }
    }
    let mut placement = Axis2Placement::IDENTITY;
    placement.translate(stretch.t);
    for &v in &stretch.vertices {
        let p = b.vertex(v)?.point;
        b.vertex_mut(v)?.point = p + stretch.t;
    }
    for &e in &stretch.moved_edges {
        if let Some(curve) = b.edge_mut(e)?.curve.as_mut() {
            curve.transform(k, &placement, None)?;
        }
    }
    for &f in &stretch.cap {
        let Some(surface) = b.face_mut(f)?.surface.as_mut() else {
            return Ok(false);
        };
        surface.transform(k, &placement, None)?;
    }
    for &e in &stretch.runners {
        let (Some(s), Some(u)) = edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        let line = Line::create_line_segment(3, vertex::point(b, s)?, vertex::point(b, u)?, None)?;
        let owner = b.edge(e)?.curve.as_ref().and_then(Curve::owner);
        let mut curve = Curve::from(line);
        curve.set_owner(owner, None);
        // the edge's tolerance on its curve, as the B-rep keeps it
        curve.set_owner_zone_tol_3d(Some(b.edge(e)?.tolerance));
        b.edge_mut(e)?.curve = Some(curve);
        edge::set_interval(b, e, &Extent1d::from_min_max(0.0, 1.0))?;
    }
    let faces: Vec<FaceId> = stretch.cap.iter().chain(&stretch.ring).copied().collect();
    for &f in &faces {
        crate::topology::trimming_tools::clear_uv_trim_curves(b, f)?;
    }
    for &f in &faces {
        crate::topology::face::p3::create_uv_trim_curves(k, b, f, true, None)?;
        let domain = crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(
            k, b, f, false, false, false,
        )?
        .domain;
        crate::topology::face::p2::set_uv_domain(b, f, &domain)?;
        b.face_mut(f)?.rectangular_trim = crate::topology::face::p2::UNSURE;
    }
    b.refresh_cached_topology();
    let valid = {
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        assert_valid(k, b, None, 2, true, &keys)?
    };
    Ok(valid && crate::topology::brep::p2::is_manifold_solid(b)?)
}

/// The ring face `f`'s surface extended by the translation's length (and a margin) across
/// each side of its parameter box whose direction at the face is not square to it: a plane
/// along `t` on the sides `t` crosses, a cylinder about `t` at its two ends. Each extension
/// is exact ([`crate::surface::surface::Surface::extended_sides`]: straight rows continue
/// as the same lines), and the face's box is widened to the extended surface's, which its
/// trims are made within. Returns whether the surface was extended or needed none.
///
/// # Errors
///
/// Those of the evaluations and the extension.
fn grow_along(k: &Kernel, b: &mut Brep, f: FaceId, stretch: &Stretch) -> Result<bool> {
    let Some(face_surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(false);
    };
    let owner = face_surface.owner();
    let surface = face_surface.clone();
    let Ok(along) = stretch.t.unitize() else {
        return Ok(false);
    };
    let dom = b.face(f)?.uv_domain;
    let (du, dv) = (dom.max.x - dom.min.x, dom.max.y - dom.min.y);
    if !(du > 0.0 && dv > 0.0) {
        return Ok(false);
    }
    // the surface's directions at the middle of the face, by central differences
    let mid = dom.evaluate(0.5, 0.5);
    let at = |u: f64, v: f64| surface.evaluate_point(k, Point2::new(u, v));
    let along_u = at(mid.x + 1e-3 * du, mid.y)? - at(mid.x - 1e-3 * du, mid.y)?;
    let along_v = at(mid.x, mid.y + 1e-3 * dv)? - at(mid.x, mid.y - 1e-3 * dv)?;
    let crosses = |d: Vec3| d.unitize().is_ok_and(|d| d.dot(along).abs() > 1e-9);
    let mut sides = Vec::new();
    if crosses(along_u) {
        sides.extend([BoxSide::UMin, BoxSide::UMax]);
    }
    if crosses(along_v) {
        sides.extend([BoxSide::VMin, BoxSide::VMax]);
    }
    if sides.is_empty() {
        return Ok(true);
    }
    let reach = stretch.t.length() * 1.01 + 10.0 * stretch.tol;
    let mut grown = match surface.extended_sides(k, &sides, Continuity::Ruled, reach) {
        Ok(grown) => grown.surface,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    grown.set_owner(owner);
    let reach_box = grown.natural_uv_domain_with_nurb(k)?;
    b.face_mut(f)?.surface = Some(grown);
    // the face's tolerance on its surface, as the B-rep keeps it
    b.sync_face_surface_tolerance(f)?;
    crate::topology::face::p2::set_uv_domain(b, f, &reach_box)?;
    Ok(true)
}
