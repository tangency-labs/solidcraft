//! A face moved along the walls it runs into: every face beside it is a plane or a cylinder the
//! move runs along, so all it does is make those walls longer or shorter ([`slide_face`]). Several
//! faces move so as one piece, with the edges between them ([`slide_faces`]).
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
//! Deviations: none (no upstream counterpart). No recursion.

use super::local_operation::{cylinder_axis, refuse_unsound, InputStanding};
use crate::curve::curve::Curve;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Reason, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::offset::offset_executive::reach::extended_as;
use crate::offset::offset_geometry_creation::{exact_collinear_line, OffsetGeometryCreation};
use crate::primitive::api_curves::create_line_segment;
use crate::query::api_queries::face_reach_box;
use crate::surface::extend::ConeForm;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::topology::brep::p2::{self, OldSurface};
use crate::topology::brep::p3::edit_brep;
use crate::topology::brep::validation::crossing::{faces_run_into, faces_through_others};
use crate::topology::edgeuse::p1::{self as eu, UvTrimCurveArg};
use crate::topology::face::{p1 as face1, p2 as face_ops, p4 as face4};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use std::collections::BTreeSet;

const OP: &str = "topology::brep::slid_face::slide_face";

/// How much further than the move each wall is run on, in lengths of the move. A wall that ends
/// where its new trim does may end short of it by rounding, taken again far from the origin.
const SPARE: f64 = 0.1;

/// What a move of several faces as one piece came to ([`slide_faces`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slid {
    /// The faces moved.
    Moved,
    /// The move takes each of them along itself only, or by less than the tolerance, so the body is
    /// the same.
    Unchanged,
    /// The move doesn't run along this face beside them, or along an edge of it that ends on them.
    HeldBy(FaceId),
    /// One of them would run through another face, or past the end of one beside it.
    InTheWay,
}

/// A straight edge along the move that is no moved face's, with one of theirs for an end or both.
struct Runner {
    edge: EdgeId,
    /// Where the edge starts and ends after the move.
    ends: [Point3; 2],
    /// The edge reaches further than it did, so the walls beside it do.
    longer: bool,
}

/// What a move of faces along their walls changes ([`plan`]).
struct Slide {
    /// The moved faces.
    faces: BTreeSet<FaceId>,
    /// The move.
    by: Vec3,
    edges: BTreeSet<EdgeId>,
    vertices: BTreeSet<VertexId>,
    /// The faces beside the moved ones.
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
    // a round slot bottom moved along itself too is where the rest of the move takes it
    let by = match face_ops::surface(b, face)?.and_then(cylinder_axis) {
        Some((placement, _)) => {
            let axis = placement.z_axis();
            by - axis * by.dot(axis)
        }
        None => by,
    };
    match plan(k, b, &BTreeSet::from([face]), by)? {
        Ok(slide) => made(k, b, &slide, true),
        Err(_) => Ok(false),
    }
}

/// Moves `faces` of the solid `b` by `by` as one rigid piece, the edges between them with them,
/// where that only makes the walls beside them longer or shorter (the module's text). For any other
/// move it says why not, with `b` as it came in.
///
/// # Errors
///
/// Those of [`slide_face`].
pub fn slide_faces(k: &mut Kernel, b: &mut Brep, faces: &[FaceId], by: Vec3) -> Result<Slid> {
    let mut moving: BTreeSet<FaceId> = faces.iter().copied().collect();
    loop {
        k.check_cancelled(OP)?;
        let why = match plan(k, b, &moving, by)? {
            Ok(slide) => {
                let moved = made(k, b, &slide, false)?;
                return Ok(if moved { Slid::Moved } else { Slid::InTheWay });
            }
            Err(why) => why,
        };
        // the flat side of a notch that gets deeper ends on the side of the block, which stays: a
        // face the move runs along is a wall like any other there
        let Slid::HeldBy(held) = why else {
            return Ok(why);
        };
        let before = moving.len();
        for v in face4::vertices(b, held, None, false, None)? {
            for f in vertex::faces(b, v)? {
                if moving.contains(&f) && runs_along(k, b, f, by)? {
                    moving.remove(&f);
                }
            }
        }
        if moving.len() == before {
            return Ok(why);
        }
        if moving.is_empty() {
            return Ok(Slid::Unchanged);
        }
    }
}

/// Whether the move `by` runs along `face`, a plane or a cylinder, also one that an earlier move
/// made longer and left without its label: an edge that it takes along leaves the face by less than
/// what stays within its tolerance.
fn runs_along(k: &Kernel, b: &Brep, face: FaceId, by: Vec3) -> Result<bool> {
    let Some(wall) = face_ops::surface(b, face)?.filter(|s| s.procedural_definition().is_none())
    else {
        return Ok(false);
    };
    let form = match ConeForm::read(k, wall)? {
        Some(form) => Some(form.implicit()),
        None => analytic_of(k, wall, b.tolerance())?
            .filter(|found| found.exact)
            .map(|found| found.implicit),
    };
    let off = match form {
        Some(Implicit::Plane { normal, .. }) => by.dot(normal).abs(),
        Some(Implicit::Cone {
            axis,
            tan_angle: 0.0,
            ..
        }) => (by - axis * by.dot(axis)).length(),
        _ => return Ok(false),
    };
    Ok(off <= (by.length() * EFF_ZERO_SQRT).min(0.25 * b.tolerance()))
}

/// Makes `slide` where the body it gives is sound. `smooth`: only where a moved face runs smoothly
/// into a wall, for a face that the local operation moves in every other case, one that fails here
/// too.
fn made(k: &mut Kernel, b: &mut Brep, slide: &Slide, smooth: bool) -> Result<bool> {
    let made = b.with_rollback_untouched(
        |b| {
            // (reading a face's reach can build a surface's cache, so this is asked in here too)
            if passes_a_skin(k, b, slide)? || (smooth && !runs_smoothly_on(k, b, slide)?) {
                return Ok(false);
            }
            let mut input = InputStanding::of(b)?;
            apply(k, b, slide)?;
            refuse_unsound(k, b, &mut input)?;
            runs_through(k, b, slide).map(|through| !through)
        },
        |r| matches!(r, Ok(true)),
    );
    let unsound = |e: &SolidError| {
        let why = e.failure().map(|f| &f.reason);
        matches!(why, Some(Reason::Offset(OffsetFailure::Unsound { .. })))
    };
    match made {
        Err(e) if unsound(&e) || (smooth && !e.is_cancelled()) => Ok(false),
        made => made,
    }
}

/// The slide that moving `faces` by `by` is, or why it is none ([`slide_faces`]).
fn plan(
    k: &Kernel,
    b: &Brep,
    faces: &BTreeSet<FaceId>,
    by: Vec3,
) -> Result<std::result::Result<Slide, Slid>> {
    let far = by.length();
    if !far.is_finite() {
        return Ok(Err(Slid::InTheWay));
    }
    if far <= b.tolerance() {
        return Ok(Err(Slid::Unchanged));
    }
    let mut edges = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    for &face in faces {
        if face_ops::surface(b, face)?.is_none() {
            return Ok(Err(Slid::HeldBy(face)));
        }
        for e in face_edges(b, face)? {
            let edge = b.edge(e)?;
            let curve = edge.curve.as_ref();
            if !curve.is_some_and(Curve::transforms_by_itself) {
                return Ok(Err(Slid::HeldBy(face)));
            }
            edges.insert(e);
            vertices.extend(edge.vertices);
        }
    }
    let mut walls: Vec<FaceId> = Vec::new();
    let mut runners: Vec<Runner> = Vec::new();
    for &v in &vertices {
        for f in vertex::faces(b, v)? {
            if faces.contains(&f) || walls.contains(&f) {
                continue;
            }
            if !runs_along(k, b, f, by)? {
                return Ok(Err(Slid::HeldBy(f)));
            }
            walls.push(f);
        }
        for e in vertex::edges(b, v, None)? {
            if edges.contains(&e) || runners.iter().any(|r| r.edge == e) {
                continue;
            }
            match runner(b, e, v, &vertices, by)? {
                Ok(runner) => runners.push(runner),
                Err(why) => return Ok(Err(why)),
            }
        }
    }
    Ok(Ok(Slide {
        faces: faces.clone(),
        by,
        edges,
        vertices,
        walls,
        runners,
    }))
}

/// Whether a moved face runs smoothly into one of its walls. The question can give `b`'s edges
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

/// Edge `e`, which ends at the vertex `v` that moves by `by`, after the move. Where its other end is
/// one of `moved` too it goes along with them, on the line it lies on. Where it is no straight edge
/// along the move a face beside it holds the faces back, and they don't go so far that its ends come
/// within their tolerances of each other, or pass each other.
fn runner(
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    moved: &BTreeSet<VertexId>,
    by: Vec3,
) -> Result<std::result::Result<Runner, Slid>> {
    let record = b.edge(e)?;
    let [start, end] = record.vertices;
    let other = if start == v { end } else { start };
    let line = record.curve.as_ref().and_then(exact_collinear_line);
    let straight_along = line
        .and_then(|(_, direction, _)| direction.unitize().ok())
        .is_some_and(|unit| (by - unit * by.dot(unit)).length() <= 0.25 * b.tolerance());
    if !straight_along {
        let beside = edge::faces(b, e, None)?;
        return Ok(Err(beside
            .first()
            .map_or(Slid::InTheWay, |&f| Slid::HeldBy(f))));
    }
    let (far, old) = (b.vertex(other)?.point, b.vertex(v)?.point);
    let new = old + by;
    let along = moved.contains(&other);
    let far_new = if along { far + by } else { far };
    let reach = vertex::tolerance(b, v)? + vertex::tolerance(b, other)?;
    let left = (new - far_new).length();
    if (new - far_new).dot(old - far) <= 0.0 || left.is_nan() || left <= reach {
        return Ok(Err(Slid::InTheWay));
    }
    Ok(Ok(Runner {
        edge: e,
        ends: if start == v {
            [new, far_new]
        } else {
            [far_new, new]
        },
        longer: along || left > (old - far).length(),
    }))
}

/// Whether the space the moved faces sweep may hold a part of another skin of the body: a
/// hollow in the material it leaves, or a separate piece in the way. By the boxes of the faces, so
/// it says so too often, never too seldom.
fn passes_a_skin(k: &Kernel, b: &Brep, slide: &Slide) -> Result<bool> {
    let shells = |f: FaceId| -> Result<Vec<_>> {
        let (one, other) = face_ops::faceuses(b, f)?;
        [one, other]
            .into_iter()
            .flatten()
            .map(|fu| Ok(b.faceuse(fu)?.shell))
            .collect()
    };
    let mut own = Vec::new();
    for &f in &slide.faces {
        own.extend(shells(f)?);
    }
    let mut others = Vec::new();
    for &g in b.face_list() {
        if !shells(g)?.iter().any(|s| own.contains(s)) {
            others.push(face_reach_box(k, b, g)?);
        }
    }
    if others.is_empty() {
        return Ok(false);
    }
    for &f in &slide.faces {
        let before = face_reach_box(k, b, f)?;
        let after = Extent3d::from_points(before.min() + slide.by, before.max() + slide.by);
        let swept = before.union(&after);
        if !others
            .iter()
            .all(|other| swept.are_disjoint(other, b.tolerance()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Makes the slide in place: the faces, their edges and vertices moved, the straight edges drawn to
/// the moved vertices, and the walls run on and trimmed again.
fn apply(k: &mut Kernel, b: &mut Brep, slide: &Slide) -> Result<()> {
    let without = |what| SolidError::invalid_input(OP, what);
    let mut placement = Axis2Placement::IDENTITY;
    placement.translate(slide.by);
    let far = slide.by.length();
    edit_brep(k, b, |k, b, scope| {
        // the faces' own trims, which hold on the moved surfaces as they are
        let mut trims: Vec<(EdgeuseId, Curve)> = Vec::new();
        let mut domains = Vec::new();
        let mut surfaces = Vec::new();
        for &face in &slide.faces {
            for u in face4::upward_edgeuses(b, face, false, None)? {
                if let Some(trim) = b.edgeuse(u)?.uv_trim_curve.as_ref() {
                    trims.push((u, trim.clone()));
                }
            }
            domains.push((face, b.face(face)?.uv_domain));
            let mut surface = face_ops::surface(b, face)?
                .ok_or_else(|| without("a moved face has no surface"))?
                .copy(k)?;
            surface.transform(k, &placement, None)?;
            surfaces.push((face, surface));
        }
        let mut walls = Vec::new();
        for &wall in &slide.walls {
            let own =
                face_ops::surface(b, wall)?.ok_or_else(|| without("a wall has no surface"))?;
            let (form, margin) = (ConeForm::read(k, own)?, far * (1.0 + SPARE));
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
                .ok_or_else(|| without("an edge of a moved face has no curve"))?;
            curve.transform(k, &placement, None)?;
            edge::replace_3d_curve(b, e, Some(curve), scope.env)?;
            edge::set_interval(b, e, &interval)?;
        }
        for r in &slide.runners {
            let [from, to] = r.ends;
            let line = Curve::from(create_line_segment(from, to)?);
            edge::replace_3d_curve(b, r.edge, Some(line), scope.env)?;
        }
        for (f, surface) in surfaces.into_iter().chain(walls) {
            let wall = !slide.faces.contains(&f);
            let named = (scope.env.key_of)(EntityRef::Face(f));
            p2::replace_surface(k, b, scope.env, f, surface, named, OldSurface::Delete, wall)?;
            if wall {
                let held =
                    face1::calculate_uv_domain_from_uv_trim_curves(k, b, f, false, false, false)?;
                face_ops::set_uv_domain(b, f, &held.domain)?;
            }
        }
        for (u, trim) in trims {
            eu::set_uv_trim_curve(b, u, UvTrimCurveArg::New(Box::new(trim)), 0.0, true, None)?;
        }
        for (face, domain) in domains {
            face_ops::set_uv_domain(b, face, &domain)?;
        }
        Ok(())
    })
}

/// Whether, after the slide, a moved face or a wall that got longer runs through another face, or
/// that cannot be told; or whether one of them, or a wall that closed over the place they left, runs
/// into a face or lies on it. The moved faces and their walls meet as they did before it, so of two
/// of them only a crossing that is found counts.
fn runs_through(k: &Kernel, b: &Brep, slide: &Slide) -> Result<bool> {
    let mut changed: Vec<FaceId> = slide.faces.iter().copied().collect();
    for &wall in &slide.walls {
        let beside = face_edges(b, wall)?;
        if slide
            .runners
            .iter()
            .any(|r| r.longer && beside.contains(&r.edge))
        {
            changed.push(wall);
        }
    }
    let found = faces_through_others(k, b, &changed)?;
    changed.extend(&slide.walls);
    let one_piece = |f: &FaceId| slide.faces.contains(f) || slide.walls.contains(f);
    Ok(!found.crossings.is_empty()
        || found
            .unread
            .iter()
            .any(|(f, g)| !(one_piece(f) && one_piece(g)))
        || !faces_run_into(k, b, &changed)?.is_empty())
}
