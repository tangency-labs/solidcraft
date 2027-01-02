//! A face moved along the walls it runs into: every face beside it is a plane or a cylinder the
//! move runs along, so all it does is make those walls longer or shorter ([`slide_face`]).
//!
//! Not upstream. A half ball that ends a pin, or the half-round bottom of a slot, meets its walls
//! smoothly. A local operation finds a moved edge again where the new surfaces of its two faces
//! cross, and smooth surfaces do not cross: they touch along the edge, where an intersection is
//! ill-conditioned (to the tolerance they touch over a band about it, not along a curve). Nothing
//! has to be intersected here, though. A plane or a cylinder that the move runs along is the same
//! surface before and after, so where the moved face meets it is where the face met it before,
//! moved: the face, its edges and its vertices all move as one rigid piece, and what else ends at
//! those vertices is a straight edge along the move, which gets longer or shorter.
//!
//! So the edit is made in place, exactly: the surface, the curves and the points are moved, the
//! straight edges drawn again to the moved vertices, the walls run on where they get longer, and
//! the walls' trims taken again. The face keeps its own trims, as its surface keeps its
//! parameters. The result passes the local operation's own final gate, and neither the moved face
//! nor a wall may run through another face, nor a wall into one. A wall whose straight edges get
//! shorter can cover more than before too: the top a boss stands on closes over the place the
//! boss's end left, and a hole that ran on up into the boss there would stand through it.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::local_operation::{cylinder_axis, refuse_unsound, InputStanding};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::offset::offset_executive::reach::extended_by_margin;
use crate::offset::offset_geometry_creation::{exact_collinear_line, OffsetGeometryCreation};
use crate::primitive::api_curves::create_line_segment;
use crate::query::api_queries::face_reach_box;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::{self, OldSurface};
use crate::topology::brep::p3::edit_brep;
use crate::topology::brep::validation::crossing::{faces_run_into, faces_through_others};
use crate::topology::edgeuse::p1::{self as eu, UvTrimCurveArg};
use crate::topology::face::{p1 as face1, p2 as face_ops};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "topology::brep::slid_face::slide_face";

/// How much further than its new trim each wall is run on, in lengths of the move. A wall that ends
/// where its trim does may end short of it by rounding, taken again far from the origin.
const SPARE: f64 = 0.1;

/// A straight edge along the move, from a vertex that stays to one of the moved face's.
struct Runner {
    edge: EdgeId,
    /// Where the edge starts and ends after the move.
    ends: [Point3; 2],
    /// The edge gets longer, so the walls beside it do.
    longer: bool,
}

/// What a move of a face along its walls changes ([`plan`]).
struct Slide {
    /// The move, less what of it runs along the face's own surface.
    by: Vec3,
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
    /// The faces beside the moved one.
    walls: Vec<FaceId>,
    runners: Vec<Runner>,
}

/// Moves `face` of the solid `b` by `by` where that only makes the walls beside it longer or
/// shorter (the module's text) and the face runs smoothly into one of them; `false`, with `b` as it
/// came in, for any other move. That is one with a face beside the moved one that is not a plane or
/// a cylinder the move runs along; one that leaves nothing of a wall's straight edge; and one after
/// which a face runs through another or a wall runs into one, or that passes a separate skin of the
/// body.
///
/// # Errors
///
/// A cancellation, and those of reading the topology; `b` is then as it came in.
pub fn slide_face(k: &mut Kernel, b: &mut Brep, face: FaceId, by: Vec3) -> Result<bool> {
    let Some(slide) = plan(b, face, by)? else {
        return Ok(false);
    };
    let made = b.with_rollback_untouched(
        |b| {
            // (reading a face's reach can build a surface's cache, so this is asked in here too)
            if passes_a_skin(k, b, face, slide.by)? || !runs_smoothly_on(k, b, &slide)? {
                return Ok(false);
            }
            let mut input = InputStanding::of(b)?;
            apply(k, b, face, &slide)?;
            refuse_unsound(k, b, &mut input)?;
            runs_through(k, b, face, &slide).map(|through| !through)
        },
        |r| matches!(r, Ok(true)),
    );
    match made {
        Err(e) if e.is_cancelled() => Err(e),
        made => Ok(made.unwrap_or(false)),
    }
}

/// How far a move by `by` takes `wall` off itself: the part of it square to a plane, or square to
/// a cylinder's axis. `None` for any other surface.
fn off_the_wall(wall: &Surface, by: Vec3) -> Option<f64> {
    if wall.procedural_definition().is_some() {
        return None;
    }
    if let Some((placement, _)) = cylinder_axis(wall) {
        let axis = placement.z_axis();
        return Some((by - axis * by.dot(axis)).length());
    }
    match AnalyticSupport::of(wall)? {
        AnalyticSupport::Plane { placement, .. } => Some(by.dot(placement.z_axis()).abs()),
        _ => None,
    }
}

/// The slide that moving `face` by `by` is, `None` where it is none ([`slide_face`]).
fn plan(b: &Brep, face: FaceId, by: Vec3) -> Result<Option<Slide>> {
    let Some(own) = face_ops::surface(b, face)? else {
        return Ok(None);
    };
    // a round slot bottom moved along itself too is where the rest of the move takes it
    let by = match cylinder_axis(own) {
        Some((placement, _)) => {
            let axis = placement.z_axis();
            by - axis * by.dot(axis)
        }
        None => by,
    };
    let tolerance = b.tolerance();
    let far = by.length();
    if !(far.is_finite() && far > tolerance) {
        return Ok(None);
    }
    // an edge that leaves its wall by less than this stays on it within its tolerance
    let slack = (far * EFF_ZERO_SQRT).min(0.25 * tolerance);
    let edges = face_edges(b, face)?;
    let mut vertices: Vec<VertexId> = Vec::new();
    for &e in &edges {
        if !b
            .edge(e)?
            .curve
            .as_ref()
            .is_some_and(Curve::transforms_by_itself)
        {
            return Ok(None);
        }
        for v in b.edge(e)?.vertices {
            if !vertices.contains(&v) {
                vertices.push(v);
            }
        }
    }
    let mut walls: Vec<FaceId> = Vec::new();
    let mut runners: Vec<Runner> = Vec::new();
    for &v in &vertices {
        for f in vertex::faces(b, v)? {
            if f == face || walls.contains(&f) {
                continue;
            }
            let along = face_ops::surface(b, f)?.and_then(|wall| off_the_wall(wall, by));
            if along.is_none_or(|off| off.is_nan() || off > slack) {
                return Ok(None);
            }
            walls.push(f);
        }
        for e in vertex::edges(b, v, None)? {
            if edges.contains(&e) {
                continue;
            }
            let Some(runner) = runner(b, e, v, &vertices, by)? else {
                return Ok(None);
            };
            runners.push(runner);
        }
    }
    Ok(Some(Slide {
        by,
        edges,
        vertices,
        walls,
        runners,
    }))
}

/// Whether the moved face runs smoothly into one of its walls. The question can give `b`'s edges
/// trims they lack, so it is asked where a refusal puts `b` back.
fn runs_smoothly_on(k: &Kernel, b: &mut Brep, slide: &Slide) -> Result<bool> {
    // the angle up to which the local operation takes two faces as smooth, and so does not cross them
    let smooth = OffsetGeometryCreation::default_tangency_tol_radians().to_degrees();
    for &e in &slide.edges {
        if edge::faces(b, e, None)?.len() == 2 && edge::is_tangent_edge(k, b, e, smooth, false)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Edge `e`, which ends at the vertex `v` that moves by `by`, after the move. `None` where it is no
/// straight edge along the move from a vertex that stays (none of `moved`), or where its ends would
/// come within their tolerances of each other or pass each other.
fn runner(
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    moved: &[VertexId],
    by: Vec3,
) -> Result<Option<Runner>> {
    let record = b.edge(e)?;
    let [start, end] = record.vertices;
    let stays = if start == v { end } else { start };
    if moved.contains(&stays) {
        return Ok(None);
    }
    let Some((_, direction, _)) = record.curve.as_ref().and_then(exact_collinear_line) else {
        return Ok(None);
    };
    let (from, old) = (b.vertex(stays)?.point, b.vertex(v)?.point);
    let new = old + by;
    let Ok(unit) = direction.unitize() else {
        return Ok(None);
    };
    let square = by - unit * by.dot(unit);
    let reach = vertex::tolerance(b, v)? + vertex::tolerance(b, stays)?;
    let left = (new - from).length();
    if square.length() > 0.25 * b.tolerance()
        || (new - from).dot(old - from) <= 0.0
        || left.is_nan()
        || left <= reach
    {
        return Ok(None);
    }
    Ok(Some(Runner {
        edge: e,
        ends: if start == v { [new, from] } else { [from, new] },
        longer: left > (old - from).length(),
    }))
}

/// Whether the space `face` sweeps, moved by `by`, may hold a part of another skin of the body: a
/// hollow in the material it leaves, or a separate piece in the way. By the boxes of the faces, so
/// it says so too often, never too seldom.
fn passes_a_skin(k: &Kernel, b: &Brep, face: FaceId, by: Vec3) -> Result<bool> {
    let shells = |f: FaceId| -> Result<Vec<_>> {
        let (one, other) = face_ops::faceuses(b, f)?;
        [one, other]
            .into_iter()
            .flatten()
            .map(|fu| Ok(b.faceuse(fu)?.shell))
            .collect()
    };
    let own = shells(face)?;
    let mut others: Vec<FaceId> = Vec::new();
    for &g in b.face_list() {
        if !shells(g)?.iter().any(|s| own.contains(s)) {
            others.push(g);
        }
    }
    if others.is_empty() {
        return Ok(false);
    }
    let before = face_reach_box(k, b, face)?;
    let after = Extent3d::from_points(before.min() + by, before.max() + by);
    let swept = before.union(&after);
    for g in others {
        if !swept.are_disjoint(&face_reach_box(k, b, g)?, b.tolerance()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Makes the slide in place: the face, its edges and vertices moved, the straight edges drawn to
/// the moved vertices, and the walls run on and trimmed again.
fn apply(k: &mut Kernel, b: &mut Brep, face: FaceId, slide: &Slide) -> Result<()> {
    let without = |what| SolidError::invalid_input(OP, what);
    let mut placement = Axis2Placement::IDENTITY;
    placement.translate(slide.by);
    let far = slide.by.length();
    edit_brep(k, b, |k, b, scope| {
        // the face's own trims, which hold on the moved surface as they are
        let mut trims: Vec<(EdgeuseId, Curve)> = Vec::new();
        for u in crate::topology::face::p4::upward_edgeuses(b, face, false, None)? {
            if let Some(trim) = b.edgeuse(u)?.uv_trim_curve.as_ref() {
                trims.push((u, trim.clone()));
            }
        }
        let domain = b.face(face)?.uv_domain;
        let mut surface = face_ops::surface(b, face)?
            .ok_or_else(|| without("the moved face has no surface"))?
            .copy(k)?;
        surface.transform(k, &placement, None)?;
        let mut walls = Vec::new();
        for &wall in &slide.walls {
            let own =
                face_ops::surface(b, wall)?.ok_or_else(|| without("a wall has no surface"))?;
            let beside = face_edges(b, wall)?;
            let longer = slide
                .runners
                .iter()
                .any(|r| r.longer && beside.contains(&r.edge));
            let margin = far * if longer { 1.0 + SPARE } else { SPARE };
            walls.push((wall, extended_by_margin(k, own, margin, &[])?));
        }
        for &v in &slide.vertices {
            let point = b.vertex(v)?.point + slide.by;
            let env = &mut *scope.env;
            vertex::set_point(
                b,
                v,
                point,
                env.records,
                env.attributes,
                env.context.as_deref_mut(),
                (env.key_of)(EntityRef::Vertex(v)),
                &|u| (env.key_of)(EntityRef::Vertexuse(u)),
            )?;
        }
        for &e in &slide.edges {
            let interval = b.edge(e)?.interval;
            let mut curve = b
                .edge(e)?
                .curve
                .clone()
                .ok_or_else(|| without("an edge of the moved face has no curve"))?;
            curve.transform(k, &placement, None)?;
            edge::replace_3d_curve(b, e, Some(curve), scope.env)?;
            edge::set_interval(b, e, &interval)?;
        }
        for r in &slide.runners {
            let [from, to] = r.ends;
            let line = Curve::from(create_line_segment(from, to)?);
            edge::replace_3d_curve(b, r.edge, Some(line), scope.env)?;
        }
        for (f, surface) in std::iter::once((face, surface)).chain(walls) {
            let named = (scope.env.key_of)(EntityRef::Face(f));
            p2::replace_surface(
                k,
                b,
                scope.env,
                f,
                surface,
                named,
                OldSurface::Delete,
                f != face,
            )?;
            if f != face {
                let held =
                    face1::calculate_uv_domain_from_uv_trim_curves(k, b, f, false, false, false)?;
                face_ops::set_uv_domain(b, f, &held.domain)?;
            }
        }
        for (u, trim) in trims {
            eu::set_uv_trim_curve(b, u, UvTrimCurveArg::New(Box::new(trim)), 0.0, true, None)?;
        }
        face_ops::set_uv_domain(b, face, &domain)
    })
}

/// Whether, after the slide, the moved face or a wall runs through another face, or that cannot be
/// told, or a wall runs into another face or lies on it ([`faces_run_into`]). Every wall is asked,
/// not only one whose straight edges got longer: a wall beside edges that got shorter can cover the
/// place the face left. The moved face and its walls meet as they did before it, so of two of them
/// only a crossing that is found counts.
fn runs_through(k: &Kernel, b: &Brep, face: FaceId, slide: &Slide) -> Result<bool> {
    let mut changed = vec![face];
    changed.extend(&slide.walls);
    let found = faces_through_others(k, b, &changed)?;
    let one_piece = |f: &FaceId| *f == face || slide.walls.contains(f);
    Ok(!found.crossings.is_empty()
        || found
            .unread
            .iter()
            .any(|(f, g)| !(one_piece(f) && one_piece(g)))
        || !faces_run_into(k, b, &slide.walls)?.is_empty())
}
