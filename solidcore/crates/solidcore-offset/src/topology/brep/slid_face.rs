//! A face moved along the walls it runs into: every face beside it is a plane or a cylinder the
//! move runs along, so all it does is make those walls longer or shorter ([`slide_face`]). A cone
//! moved along its normals is moved along its axis, and slides so too ([`slide_cone`]).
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
//! parameters. The result passes the local operation's own final gate, and no face that moved or
//! grew may run through another.
//!
//! A cone that runs to its own tip has no crossings to find there either. Each of its points moved
//! along its own normal leaves the tip: the offset is cut off short of it or opens round it, and
//! the faces beside the cone meet it there no more. The cone that the offset is a part of is the
//! same cone further along its axis, tip and all. The plane that its tip lies on closes over the
//! place a cone leaves. A hole that ends under the cone, or a pin that reaches into the groove,
//! would come through the plane there, so such a move is refused.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::local_operation::{
    curved_supports, cylinder_axis, keep_analytic, refuse_unsound, InputStanding,
};
use crate::curve::curve::Curve;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::offset::offset_executive::reach::extended_as;
use crate::offset::offset_faces::outward_move;
use crate::offset::offset_geometry_creation::{exact_collinear_line, OffsetGeometryCreation};
use crate::primitive::api_curves::create_line_segment;
use crate::query::api_queries::face_reach_box;
use crate::surface::extend::ConeForm;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::recognise::analytic_of;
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
    /// Nothing is left of the edge: its ends would come within their tolerances of each other, or
    /// pass each other.
    closes: bool,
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
/// which a face runs through another, or that passes a separate skin of the body.
///
/// # Errors
///
/// A cancellation, and those of reading the topology; `b` is then as it came in.
pub fn slide_face(k: &mut Kernel, b: &mut Brep, face: FaceId, by: Vec3) -> Result<bool> {
    match plan(k, b, face, by, true)? {
        Some(slide) if !slide.runners.iter().any(|r| r.closes) => made(k, b, face, &slide, true),
        _ => Ok(false),
    }
}

/// Moves the conical `face` of the solid `b` by `distance` along its outward normals, where the
/// faces beside it are planes and cylinders that the cone's axis runs along: the face slides along
/// its axis (the module's text, solidcraft#46300). Returns the axes of the cylinders run on beside
/// it, each a point on it and its direction; `None`, with `b` as it came in, for any other face, and
/// for a move after which a face runs through another or that passes a separate skin of the body.
///
/// # Errors
///
/// [`OffsetFailure::EdgeVanishes`] where nothing would be left of a straight edge between two of
/// those faces; those of [`slide_face`], and of reading the surfaces. `b` is then as it came in,
/// but for a cancellation once the face has moved: work on a copy.
pub fn slide_cone(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    distance: f64,
) -> Result<Option<Vec<(Point3, Vec3)>>> {
    let own = match face_ops::surface(b, face)? {
        Some(own) => form_of(k, own)?,
        None => None,
    };
    let axis = match own {
        Some(Implicit::Cone {
            axis, tan_angle, ..
        }) if tan_angle != 0.0 => axis,
        _ => return Ok(None),
    };
    // (a cone's normal leans along its axis by the same part at each of its points)
    let by = axis * (distance / outward_move(k, b, face, axis)?);
    let Some(slide) = plan(k, b, face, by, false)? else {
        return Ok(None);
    };
    if let Some(gone) = slide.runners.iter().find(|r| r.closes) {
        let closes = OffsetFailure::EdgeVanishes {
            edge: Some(gone.edge),
            face: Some(face),
        };
        return Err(Failure::new(OP, closes).into_error());
    }
    let walls = slide.walls.iter();
    let rounds = curved_supports(walls.filter_map(|&f| b.face(f).ok()?.surface.as_ref()));
    if !made(k, b, face, &slide, false)? {
        return Ok(None);
    }
    // (a cylinder that does not go all round its axis ran on round it too, where it has no
    // parameters of its own: it is one again on the spans its face uses, as after a face's move by
    // the local operation, solidcraft#33860)
    keep_analytic(k, b, &rounds).map(Some)
}

/// Makes `slide` of `face` where the body it gives is sound. `smooth`: only where the face runs
/// smoothly into a wall, for a face that the local operation moves in every other case. For any
/// other face the walls that got shorter are asked about too ([`runs_through`]).
fn made(k: &mut Kernel, b: &mut Brep, face: FaceId, slide: &Slide, smooth: bool) -> Result<bool> {
    let made = b.with_rollback_untouched(
        |b| {
            // (reading a face's reach can build a surface's cache, so this is asked in here too)
            if passes_a_skin(k, b, face, slide.by)? || (smooth && !runs_smoothly_on(k, b, slide)?) {
                return Ok(false);
            }
            let mut input = InputStanding::of(b)?;
            apply(k, b, face, slide)?;
            if !smooth {
                name_walls(k, b, &slide.walls)?;
            }
            refuse_unsound(k, b, &mut input)?;
            runs_through(k, b, face, slide, !smooth).map(|through| !through)
        },
        |r| matches!(r, Ok(true)),
    );
    match made {
        Err(e) if e.is_cancelled() => Err(e),
        made => Ok(made.unwrap_or(false)),
    }
}

/// The plane, cylinder or cone that `s` is, also where an earlier move made it longer and left it
/// without its label.
fn form_of(k: &Kernel, s: &Surface) -> Result<Option<Implicit>> {
    if s.procedural_definition().is_some() {
        return Ok(None);
    }
    if let Some(form) = ConeForm::read(k, s)? {
        return Ok(Some(form.implicit()));
    }
    // (with no tolerance to spare it is that surface, or none)
    Ok(analytic_of(k, s, 0.0)?.map(|found| found.implicit))
}

/// How far a move by `by` takes `wall` off itself: the part of it square to a plane, or square to
/// a cylinder's axis. `None` for any other surface, and where `labelled` for one without its label.
fn off_the_wall(k: &Kernel, wall: &Surface, by: Vec3, labelled: bool) -> Result<Option<f64>> {
    if labelled && AnalyticSupport::of(wall).is_none() {
        return Ok(None);
    }
    Ok(match form_of(k, wall)? {
        Some(Implicit::Plane { normal, .. }) => Some(by.dot(normal).abs()),
        Some(Implicit::Cone {
            axis,
            tan_angle: 0.0,
            ..
        }) => Some((by - axis * by.dot(axis)).length()),
        _ => None,
    })
}

/// The slide that moving `face` by `by` is, `None` where it is none ([`slide_face`]). `labelled`:
/// only between walls that still have their labels, for a face that the local operation moves
/// between others.
fn plan(k: &Kernel, b: &Brep, face: FaceId, by: Vec3, labelled: bool) -> Result<Option<Slide>> {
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
            let along = match face_ops::surface(b, f)? {
                Some(wall) => off_the_wall(k, wall, by, labelled)?,
                None => None,
            };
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
/// straight edge along the move from a vertex that stays (none of `moved`).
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
    if square.length() > 0.25 * b.tolerance() {
        return Ok(None);
    }
    Ok(Some(Runner {
        edge: e,
        ends: if start == v { [new, from] } else { [from, new] },
        longer: left > (old - from).length(),
        closes: (new - from).dot(old - from) <= 0.0 || left.is_nan() || left <= reach,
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
            let form = ConeForm::read(k, own)?;
            walls.push((wall, extended_as(k, own, form.as_ref(), margin, &[])?));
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

/// Gives the `walls` of a slid cone, which [`apply`] ran on along their nets, their labels back,
/// as the local operation does where it copies its result: a plane, or a cylinder as a cone of no
/// angle, on the net's own parameters, so the trims hold on it as they are. Left without them, a
/// groove's floor was no cylinder any more, its radius gone, as [`keep_analytic`] leaves a net that
/// closes on itself alone, and a flat face beside the cone could not be moved after it
/// (solidcraft#46300). A net that is neither to within the body's tolerance stays as it is.
fn name_walls(k: &Kernel, b: &mut Brep, walls: &[FaceId]) -> Result<()> {
    for &wall in walls {
        let Some(net) = face_ops::surface(b, wall)? else {
            continue;
        };
        let found = net.copy_and_add_analytics_within(k, b.tolerance())?;
        let plane = matches!(
            AnalyticSupport::of(&found),
            Some(AnalyticSupport::Plane { .. })
        );
        if plane || cylinder_axis(&found).is_some() {
            if let Some(named) = net.in_its_place(found) {
                b.face_mut(wall)?.surface = Some(named);
            }
        }
    }
    Ok(())
}

/// Whether, after the slide, the moved face or a wall that got longer runs through another face, or
/// that cannot be told. The moved face and its walls meet as they did before it, so of two of them
/// only a crossing that is found counts. `every_wall`: the same of a wall that got shorter, which
/// may have closed over the place the face left, and whether one of them all lies on another face
/// of the body now, as on the end of a hole.
fn runs_through(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    slide: &Slide,
    every_wall: bool,
) -> Result<bool> {
    let mut changed = vec![face];
    for &wall in &slide.walls {
        let beside = face_edges(b, wall)?;
        if every_wall
            || slide
                .runners
                .iter()
                .any(|r| r.longer && beside.contains(&r.edge))
        {
            changed.push(wall);
        }
    }
    let found = faces_through_others(k, b, &changed)?;
    let one_piece = |f: &FaceId| *f == face || slide.walls.contains(f);
    let through = !found.crossings.is_empty()
        || found
            .unread
            .iter()
            .any(|(f, g)| !(one_piece(f) && one_piece(g)));
    Ok(through || every_wall && !faces_run_into(k, b, &changed)?.is_empty())
}
