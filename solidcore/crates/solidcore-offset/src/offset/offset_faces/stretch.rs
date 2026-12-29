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
//!
//! The construction is chosen from the geometry before any is built ([`plan`] first, as
//! `solidcore/AGENTS.md` §4b asks). Offset Face builds the stretch wherever [`plan`] applies.
//! Transform Face first moves the face alone, as it always has, and builds the stretch where
//! that is refused. Both go on to their other construction (rounds off and back on) where
//! [`plan`] does not apply or the stretch leaves no valid body, as where it passes a separate
//! piece whole. Where both would build they give the same body: no ring face changes under `t`, so
//! the face and its rounds only translate.

use super::{face_across, face_edges, retrim_faces_across, tolerances};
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
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
use crate::topology::brep::validation::assert_valid;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The tangency the cap's flood crosses, in degrees (as the blends that follow are found).
const TANGENCY_TOL_DEG: f64 = super::TANGENCY_TOL_DEG;

/// The part of the body's tolerance that a plane or cylinder may move across itself and still
/// count as kept by the translation: a frame read back from a record carries rounding (an
/// axis off by 3e-16), which an exact test reads as a move across the surface.
const SLIP: f64 = 1e-3;

/// How far a translation `t` moves a plane or a cylinder across itself: along the plane's
/// normal, or square to the cylinder's axis. `None` for any other surface.
///
/// # Errors
///
/// Those of the face's surface lookup.
fn slip_across(b: &Brep, f: FaceId, t: Vec3) -> Result<Option<f64>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    Ok(match surface.kind() {
        SurfaceKind::Plane(p) => {
            let p = p.position();
            p.x_axis()
                .cross(p.y_axis())
                .unitize()
                .ok()
                .map(|n| t.dot(n).abs())
        }
        SurfaceKind::Cone(c) if c.cylinder || c.semi_angle_deg == 0.0 => c
            .rev
            .position
            .z_axis()
            .unitize()
            .ok()
            .map(|a| (t - a * t.dot(a)).length()),
        _ => None,
    })
}

/// Whether the translation `t` changes the surface of face `f`; `None` where that is not decided.
///
/// # Errors
///
/// Those of the face's surface lookup; a cancel or the work limit spent.
pub(super) fn changes(k: &Kernel, b: &Brep, f: FaceId, t: Vec3, tol: f64) -> Result<Option<bool>> {
    if let Some(slips) = slip_across(b, f, t)? {
        return Ok(Some(slips > SLIP * tol));
    }
    let Ok(motion) = FaceMotion::new(t, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0) else {
        return Ok(None);
    };
    match transformed_face_surface(k, b, f, &motion) {
        Ok(moved) => Ok(Some(moved.is_some())),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// What a stretch moves: found by [`plan`], applied by [`apply`].
#[derive(Debug)]
pub(super) struct Stretch {
    /// The translation.
    t: Vec3,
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
    let changes = |b: &Brep, f: FaceId| changes(k, b, f, t, tol);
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
                Some(true) if hangs_on(k, b, g, tol, &changes)? => cap.push(g),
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
        cap,
        ring,
        growing,
        vertices,
        moved_edges,
        runners,
    }))
}

/// Whether the face `g` can hang on a moved face: a round (a constant or variable round
/// between two faces, [`identify_fillet`]), or a face that meets the faces round it as a
/// round or a corner patch does: at least three edges, at least two of them tangent, and
/// each edge that is not tangent on a face the translation keeps (a round put back by an
/// earlier edit, whose surface runs past its rails so that [`identify_fillet`] does not
/// find them, cut off square by the floor), but never a plane (a flat face rounded all
/// round meets its rounds tangentially as well). A ball's sphere beside its rounded flat,
/// with one edge, does not hang on the flat (#22811).
///
/// # Errors
///
/// Those of the topology queries, of the round's recognition and of `changes`.
fn hangs_on(
    k: &Kernel,
    b: &mut Brep,
    g: FaceId,
    tol: f64,
    changes: &dyn Fn(&Brep, FaceId) -> Result<Option<bool>>,
) -> Result<bool> {
    let options = IdentifyFilletOptions {
        tol_3d: tol,
        tangency_tol_deg: TANGENCY_TOL_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: false,
    };
    // a round or a corner patch is curved: a flat face rounded all round (a block's bottom
    // under its rim's rounds) meets its rounds tangentially too, but it is a wall the
    // translation would carry off, not a round on the moved face. Asked before the round's
    // recognition, which takes a flat side between two rounds (a link's other side, a rounded
    // hexagon's next one) for a round of the two: the stretch then carried off the whole part.
    if matches!(
        crate::topology::face::p2::surface(b, g)?.map(crate::surface::surface::Surface::kind),
        None | Some(SurfaceKind::Plane(_))
    ) {
        return Ok(false);
    }
    if identify_fillet(k, b, g, &options)?.is_fillet {
        return Ok(true);
    }
    let edges = face_edges(b, g)?;
    if edges.len() < 3 {
        return Ok(false);
    }
    let mut tangent = 0;
    for e in edges {
        let Some(h) = face_across(b, e, g)? else {
            return Ok(false);
        };
        if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            tangent += 1;
        } else if changes(b, h)? != Some(false) {
            return Ok(false);
        }
    }
    Ok(tangent >= 2)
}

/// A cylinder (a cone of semi-angle 0 too) about `along`, `surface`, continued `reach` past
/// each end of the face box `dom` along its axis ([`crate::surface::surface::Surface::continued`]):
/// the same cylinder over a longer box, where a B-spline extension would keep its points
/// but not its kind, and a later move of a face it rounds could not continue it exactly.
/// `None` for another surface, or a cylinder about another axis.
///
/// # Errors
///
/// Those of the domain query; an unported or cancelled continuation; another refusal of
/// it, as the continuation's error.
fn along_its_axis(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    dom: &crate::geom::extent2d::Extent2d,
    along: Vec3,
    reach: f64,
) -> Result<Option<crate::surface::surface::Surface>> {
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(None);
    };
    if !(cone.cylinder || cone.semi_angle_deg == 0.0) {
        return Ok(None);
    }
    let Ok(axis) = cone.rev.position.z_axis().unitize() else {
        return Ok(None);
    };
    if axis.cross(along).length() > 1e-9 {
        return Ok(None);
    }
    let mut grown = surface.clone();
    let mut box_now = *dom;
    for side in BoxSide::ALL {
        if crate::surface::extend::round_the_axis(&grown, side) != Some(false) {
            continue;
        }
        grown = grown.continued(k, &box_now, side, reach)?;
        box_now = grown.natural_uv_domain_with_nurb(k)?;
    }
    Ok(Some(grown))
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
    // no tolerance raised to cover a gap: the translation is exact, so a trim that meets
    // its vertex only within a larger tolerance is a wrong body, which the check refuses
    for &f in &faces {
        crate::topology::face::p3::create_uv_trim_curves(k, b, f, false, None)?;
        let domain = crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(
            k, b, f, false, false, false,
        )?
        .domain;
        crate::topology::face::p2::set_uv_domain(b, f, &domain)?;
        b.face_mut(f)?.rectangular_trim = crate::topology::face::p2::UNSURE;
    }
    // the faces across the ring's edges lost their trims of those edges with the ring's
    retrim_faces_across(k, b, &faces, false)?;
    b.refresh_cached_topology();
    // the check grows a tolerance to cover an edge's end off its vertex: the translation is
    // exact, so a gap that needs a larger tolerance is a wrong body, refused here
    let before = tolerances(b)?;
    let valid = {
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        assert_valid(k, b, None, 2, true, &keys)?
    };
    if tolerances(b)?
        .iter()
        .zip(&before)
        .any(|(now, was)| now > was)
    {
        return Ok(false);
    }
    if !(valid && crate::topology::brep::p2::is_manifold_solid(b)?) {
        return Ok(false);
    }
    // The check above does not see a wall of a pocket that has grown out through the far side
    // of the body, so the faces that moved or grew are tested against every face they share
    // no edge with.
    let reaching: Vec<FaceId> = stretch
        .cap
        .iter()
        .chain(&stretch.growing)
        .copied()
        .collect();
    let changed: Vec<EdgeId> = stretch
        .moved_edges
        .iter()
        .chain(&stretch.runners)
        .copied()
        .collect();
    Ok(
        !crate::offset::offset_executive::breakthrough::outlines_cross(
            k,
            b,
            &stretch.ring,
            &changed,
        )? && !crate::offset::offset_executive::breakthrough::faces_break_through(k, b, &reaching)?
            && crate::offset::offset_executive::breakthrough::skins_in_place(k, b)?,
    )
}

/// The ring face `f`'s surface extended by its reach across each side of its parameter box
/// whose direction at the face is not square to it: a plane
/// along `t` on the sides `t` crosses, a cylinder about `t` at its two ends. Each extension
/// is exact ([`crate::surface::surface::Surface::extended_sides`]: straight rows continue
/// as the same lines), and the face's box is widened to the extended surface's, which its
/// trims are made within. Returns whether the surface was extended or needed none.
///
/// The reach is derived, not a share of the move (`docs/offset-and-shell.md` §9.5): every
/// point of the cap moves by `t`, so the moved boundary lies within `|t|` of a point of the
/// face, so of its box; the face's boundary stands off its surface by up to the largest
/// tolerance of its vertices and edges, which the reach adds.
///
/// # Errors
///
/// Those of the evaluations, the topology queries and the extension.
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
    let mut stand_off = 0.0_f64;
    for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
        stand_off = stand_off.max(b.vertex(v)?.tolerance);
    }
    for e in face_edges(b, f)? {
        stand_off = stand_off.max(b.edge(e)?.tolerance);
    }
    let reach = stretch.t.length() + stand_off;
    let grown = match along_its_axis(k, &surface, &dom, along, reach)? {
        Some(cylinder) => Ok(cylinder),
        None => surface
            .extended_sides(k, &sides, Continuity::Ruled, reach)
            .map(|grown| grown.surface),
    };
    let mut grown = match grown {
        Ok(grown) => grown,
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
