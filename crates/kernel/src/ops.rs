//! Operations on bodies: booleans, placements and splits by a plane, in scx. Bodies apart from
//! each other join without any intersection work, side by side (`scx_brep::compound`).

use crate::placement::Rigid;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::{Vec2, Vec3};

use crate::body::Body;
use crate::history::{BodyHistory, History};
use crate::{KernelError, Result};

pub use solidcraft_kernel_api::BoolOp;

/// Boolean of two bodies in scx. The result may be empty (`Ok(None)`) for a cut that removes
/// everything or an intersection of disjoint bodies.
///
/// The result carries its exact history ([`Body::history`]) over the operands `[a, b]`, from
/// scx's changes. A cut by a tool
/// apart from the body is the body itself (its faces and edges kept), and their intersection empty.
pub fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    // Stopped by its watch (an agent's request cancelled while it computes, #1989): no more
    // booleans.
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("boolean"));
    }
    crate::profile::timed(crate::profile::Kind::Boolean, "boolean", || {
        // A tool apart from the body (their exact boxes, grown by the tolerances, do not meet)
        // leaves a cut the body itself and an intersection nothing, with no intersection work.
        if matches!(op, BoolOp::Cut | BoolOp::Intersect) && apart(a, b)? {
            return Ok(match op {
                BoolOp::Cut => Some(crate::boolean_record::operand(a, 0, &crate::record::counts(&[a, b]))),
                _ => None,
            });
        }
        let r = crate::route::boolean(a, b, op);
        with_operand_roles(a, b, op, r)
    })
}

/// The union of `bodies` (at least one), one scx boolean after another.
///
/// The result carries its exact history over `bodies` in order, as [`boolean`]'s does, and
/// what the operands' faces stood for (their regularization protection and the planar roles on
/// supports it kept).
pub fn union_all(bodies: &[&Body]) -> Result<Body> {
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("union"));
    }
    crate::profile::timed(crate::profile::Kind::Boolean, "union_all", || {
        if bodies.is_empty() {
            return Err(KernelError::Invalid("a union of no bodies".into()));
        }
        let body = union_steps(bodies)?.inherit_split_lines(bodies);
        carry_imported_sources(body, bodies, |_| true).with_preserved_union_planar_sources(bodies)
    })
}

/// The union of `bodies`, each joined to the union of those before it, with its history composed
/// over all of them.
fn union_steps(bodies: &[&Body]) -> Result<Body> {
    let counts = crate::record::counts(bodies);
    let n = bodies.len();
    let Some((first, rest)) = bodies.split_first() else {
        return Err(KernelError::Invalid("a union of no bodies".into()));
    };
    let mut cur = crate::boolean_record::operand(first, 0, &counts);
    for (k, b) in rest.iter().enumerate() {
        let step = crate::route::boolean(&cur, b, BoolOp::Union)?.ok_or_else(|| KernelError::Failed("a union is empty".into()))?;
        let kept = crate::boolean_record::kept(b, k + 1, n);
        let history = (|| crate::boolean_record::composed(step.history()?.clone().over(&[cur.history()?, kept.as_ref()?])))();
        cur = step.with_checked_history(history, &counts);
    }
    Ok(cur)
}

/// Whether B-rep bodies `a` and `b` are apart: their exact boxes, each grown by twice its
/// body's tolerance (as [`union_apart`] takes them), do not meet. Never for a mesh body. The
/// way to skip work on bodies that cannot meet: a mesh's box is not the body's.
pub fn apart(a: &Body, b: &Body) -> Result<bool> {
    if a.is_mesh() || b.is_mesh() {
        return Ok(false);
    }
    // Every vertex and analytic edge point lies in the body's exact box, so where two bodies'
    // inner boxes, grown alike, meet, their exact boxes meet too, and nothing need be measured.
    if let (Some(va), Some(vb)) = (grown_inner_box(a), grown_inner_box(b))
        && va.meets(&vb)
    {
        return Ok(false);
    }
    let grown = |x: &Body| reach_box(x).map(|bb| bb.inflated(2.0 * x.tolerance()));
    Ok(!grown(a)?.meets(&grown(b)?))
}

/// A box no part of B-rep body `x` lies outside, for telling bodies that cannot meet: its exact
/// box, and where a free-form face of it is creased also the box of its faces' control points. The
/// exact box may leave a crease's ridge out (scx row PF10912), and two bodies that meet there only
/// would be told apart.
fn reach_box(x: &Body) -> Result<solidcraft_geom::Aabb3> {
    let mut b = x.exact_bounds()?;
    let body = x.scx()?;
    let creased = |f: scx_brep::Face<'_>| match f.surface() {
        scx_surface::Surface::Nurbs(n) => [scx_nurbs_surface::ParamAxis::U, scx_nurbs_surface::ParamAxis::V]
            .into_iter()
            .map(|axis| n.knot_vector(axis))
            .any(|k| k.interior_breakpoints().any(|(_, times)| times >= k.degree())),
        _ => false,
    };
    if body.faces().any(creased)
        && let Some(all) = body.bounding_box()
    {
        let (lo, hi) = (all.min(), all.max());
        b.add(Vec3::new(lo.x, lo.y, lo.z));
        b.add(Vec3::new(hi.x, hi.y, hi.z));
    }
    Ok(b)
}

/// A boolean's result with what its operands' faces stood for carried over: regularization
/// protection, the lines they were split along on purpose, exact imported face identities carried
/// through [`Body::history`], and the planar construction and shell roles on supports it kept.
fn with_operand_roles(a: &Body, b: &Body, op: BoolOp, r: Result<Option<Body>>) -> Result<Option<Body>> {
    let r = r
        .map(|result| result.map(|body| body.inherit_regularization_protection(a).inherit_regularization_protection(b).inherit_split_lines(&[a, b])));
    match op {
        BoolOp::Cut => r.and_then(|result| {
            result
                .map(|body| carry_imported_sources(body, &[a, b], |operand| operand == 0).with_preserved_boolean_planar_sources(a, b, true))
                .transpose()
        }),
        BoolOp::Union => r.and_then(|result| {
            result.map(|body| carry_imported_sources(body, &[a, b], |_| true).with_preserved_union_planar_sources(&[a, b])).transpose()
        }),
        // Every face of an intersection lies on one operand's face, as a union's does: the same
        // roles carry over (#565).
        BoolOp::Intersect => r.and_then(|result| {
            result.map(|body| carry_imported_sources(body, &[a, b], |_| true).with_preserved_union_planar_sources(&[a, b])).transpose()
        }),
    }
}

/// Carry [`crate::FaceSource::Imported`] identities from allowed operands onto `body` through its
/// exact B-rep [`Body::history`]: kept, modified or split faces keep their imported identity;
/// generated faces, faces from disallowed operands (such as a `Cut` tool) and faces merged from
/// differing sources stay `None`.
fn carry_imported_sources(body: Body, operands: &[&Body], allowed: impl Fn(usize) -> bool) -> Body {
    let has_imported = operands.iter().enumerate().any(|(k, b)| {
        allowed(k) && b.face_sources().is_some_and(|sources| sources.iter().flatten().any(|s| matches!(s, crate::FaceSource::Imported { .. })))
    });
    if !has_imported {
        return body;
    }
    let Some(history) = body.history() else {
        return body;
    };
    if history.faces.len() != body.face_count() {
        return body;
    }
    let origin_source = |origin: &crate::history::FaceOrigin| match *origin {
        crate::history::FaceOrigin::Face { operand, face } if allowed(operand) => operands
            .get(operand)
            .and_then(|b| b.face_sources())
            .and_then(|sources| sources.get(face))
            .and_then(Option::as_ref)
            .filter(|s| matches!(s, crate::FaceSource::Imported { .. }))
            .cloned(),
        _ => None,
    };
    let mapped: Vec<Option<crate::FaceSource>> = history
        .faces
        .iter()
        .map(|f| {
            if f.change == crate::history::Change::Generated {
                return None;
            }
            let mut sources = f.origins.iter().map(&origin_source);
            let first = sources.next().flatten()?;
            sources.all(|s| s.as_ref() == Some(&first)).then_some(first)
        })
        .collect();
    if mapped.iter().all(Option::is_none) {
        return body;
    }
    body.with_face_sources(Some(std::sync::Arc::new(mapped)))
}

/// The union of bodies when no two of them meet or touch, as one body of several pieces (see
/// [`join_apart`]); `None` when fewer than two are given, one is a mesh, or two of them are not
/// apart (their exact boxes, grown by the bodies' tolerances, overlap; two bodies whose vertex
/// boxes overlap are not apart without measuring the exact boxes).
pub fn union_apart(bodies: &[Body]) -> Result<Option<Body>> {
    crate::profile::timed(crate::profile::Kind::Boolean, "union_apart", || {
        if bodies.len() < 2 || bodies.len() > 10_000 || bodies.iter().any(Body::is_mesh) {
            return Ok(None);
        }
        // Every vertex and analytic edge point lies in its body's exact box, so where two bodies'
        // inner boxes, grown alike, meet, their exact boxes meet too: the answer is `None` without
        // measuring any exact box, which on a rounded spline body can take tens of seconds.
        let inner_boxes: Vec<solidcraft_geom::Aabb3> = bodies.iter().filter_map(grown_inner_box).collect();
        if any_two_meet(&inner_boxes) {
            return Ok(None);
        }
        let cold = bodies.iter().filter(|b| !b.has_cached_bounds()).count();
        let boxes: Vec<solidcraft_geom::Aabb3> = if cold > 1 {
            crate::par::map_on_threads(bodies, 16, |b| reach_box(b).map(|bb| bb.inflated(2.0 * b.tolerance())))
                .into_iter()
                .map(|r| r.unwrap_or_else(|| Err(KernelError::Internal("parallel bounds worker failed".into()))))
                .collect::<Result<Vec<_>>>()?
        } else {
            bodies.iter().map(|b| reach_box(b).map(|bb| bb.inflated(2.0 * b.tolerance()))).collect::<Result<Vec<_>>>()?
        };
        if any_two_meet(&boxes) {
            return Ok(None);
        }
        join_apart(bodies)
    })
}

/// A box of points guaranteed to lie on B-rep body `x`: its vertices and sampled interior points
/// on its curved edges, so cylinders/revolved solids whose vertices all sit on one seam line
/// still have a full 3D inner box. Strictly inside the body's exact box.
pub(crate) fn inner_box(x: &Body) -> Option<solidcraft_geom::Aabb3> {
    let body = x.scx().ok()?;
    let mut b = solidcraft_geom::Aabb3::EMPTY;
    for v in body.vertices() {
        let p = v.point();
        b.add(Vec3::new(p.x, p.y, p.z));
    }
    let samples: u32 = if body.edges().len() <= 256 { 8 } else { 4 };
    for e in body.edges() {
        if let scx_brep::EdgeShape::Curve { curve, interval } = e.shape()
            && !matches!(curve, scx_curve::Curve::Line(_))
        {
            let (t0, t1) = (interval.min(), interval.max());
            if t0.is_finite() && t1.is_finite() {
                for i in 1..samples {
                    let p = curve.point(t0 + (t1 - t0) * f64::from(i) / f64::from(samples));
                    let p = Vec3::new(p.x, p.y, p.z);
                    if p.is_finite() {
                        b.add(p);
                    }
                }
            }
        }
    }
    (!b.is_empty()).then_some(b)
}

/// [`inner_box`] grown by twice the body's tolerance (as its exact box is in [`apart`] and
/// [`union_apart`]). It lies inside the grown exact box, so where two of them meet, the exact boxes
/// meet too.
fn grown_inner_box(x: &Body) -> Option<solidcraft_geom::Aabb3> {
    inner_box(x).map(|b| b.inflated(2.0 * x.tolerance()))
}

/// Whether any two of `boxes` meet, swept along x: only boxes whose x ranges overlap are compared.
fn any_two_meet(boxes: &[solidcraft_geom::Aabb3]) -> bool {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&i, &j| boxes.get(i).map(|b| b.min.x).unwrap_or(0.0).total_cmp(&boxes.get(j).map(|b| b.min.x).unwrap_or(0.0)));
    for (k, &i) in order.iter().enumerate() {
        let Some(a) = boxes.get(i) else { continue };
        for &j in order.iter().skip(k + 1) {
            let Some(b) = boxes.get(j) else { continue };
            if b.min.x > a.max.x {
                break;
            }
            if a.meets(b) {
                return true;
            }
        }
    }
    false
}

/// Candidate index pairs `[a, b]` (`a < b`) of `pieces` whose exact bounding boxes (each grown
/// by its tolerance) meet, swept along x. Pieces whose exact bounds are unavailable or
/// non-finite are conservatively paired with every other piece.
pub fn overlapping_piece_pairs(pieces: &[Body]) -> Vec<[usize; 2]> {
    let mut boxed: Vec<(usize, solidcraft_geom::Aabb3)> = Vec::with_capacity(pieces.len());
    let mut unboxed: Vec<usize> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        match p.exact_bounds() {
            Ok(b) if !b.is_empty() && b.min.is_finite() && b.max.is_finite() => {
                boxed.push((i, b.inflated(p.tolerance())));
            }
            _ => unboxed.push(i),
        }
    }
    boxed.sort_by(|(_, a), (_, b)| a.min.x.total_cmp(&b.min.x));
    let mut candidates: Vec<[usize; 2]> = Vec::new();
    for (k, &(i, ba)) in boxed.iter().enumerate() {
        for &(j, bb) in boxed.iter().skip(k + 1) {
            if bb.min.x > ba.max.x {
                break;
            }
            if ba.meets(&bb) {
                candidates.push([i.min(j), i.max(j)]);
            }
        }
    }
    for &u in &unboxed {
        for other in 0..pieces.len() {
            if other == u || (other < u && unboxed.contains(&other)) {
                continue;
            }
            candidates.push([u.min(other), u.max(other)]);
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    candidates
}

/// Bodies the caller knows are apart (no two meet or touch), as one body of several pieces,
/// without any intersection work: [`union_apart`] without its check, for tools whose making
/// shows they are apart. Each face and edge of the result is its piece's own (its history over
/// `bodies`). `None` for fewer than two bodies or a mesh.
pub fn join_apart(bodies: &[Body]) -> Result<Option<Body>> {
    if bodies.len() < 2 || bodies.len() > 10_000 || bodies.iter().any(Body::is_mesh) {
        return Ok(None);
    }
    let (joined, maps) = joined(bodies)?;
    let counts: Vec<(usize, usize)> = bodies.iter().map(|b| (b.face_count(), b.edge_count())).collect();
    let operands = bodies.iter().zip(&maps).map(|(b, m)| Ok((b.scx_held()?.ids(), Some(m)))).collect::<Result<Vec<_>>>()?;
    let history = crate::history::of_part(joined.scx()?, &operands);
    Ok(Some(joined.with_checked_history(Some(history), &counts)))
}

/// Bodies (apart from each other) as one body of several pieces, their face sources carried.
pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
    match pieces.len() {
        0 => Ok(None),
        1 => Ok(pieces.into_iter().next()),
        _ => joined(&pieces).map(|(body, _)| Some(body)),
    }
}

/// `bodies` side by side, as one body (`scx_brep::compound`), and where its items come from.
fn joined(bodies: &[Body]) -> Result<(Body, Vec<scx_brep::IdMap>)> {
    let breps = bodies.iter().map(Body::scx).collect::<Result<Vec<_>>>()?;
    let (brep, maps) = scx_brep::compound(&breps, &scx_brep::Document::default()).map_err(|e| KernelError::Failed(format!("pieces: {e}")))?;
    let mut body = Body::of_brep(brep);
    let mapped = if bodies.iter().any(|b| b.face_sources().is_some()) {
        // Each result face's source: the source of the piece's face it was.
        let mut sources: Vec<Option<crate::FaceSource>> = vec![None; body.face_count()];
        for (b, map) in bodies.iter().zip(&maps) {
            let (Some(own), Ok(piece)) = (b.face_sources(), b.scx()) else { continue };
            for (f, face) in piece.faces().enumerate() {
                if let Some(to) = map.face(face.id()).and_then(|id| body.face_index(id))
                    && let Some(slot) = sources.get_mut(to)
                {
                    *slot = own.get(f).cloned().flatten();
                }
            }
        }
        Some(std::sync::Arc::new(sources))
    } else {
        None
    };
    body = body.with_face_sources(mapped);
    body.regularization_protected = bodies.iter().any(|b| b.regularization_protected);
    Ok((body, maps))
}

/// Affine transform by a column-major 4x4 matrix (rotations, translations, reflections,
/// scalings), in scx (`Draft::transform`): every face, edge and vertex is mapped and keeps its id,
/// so the result's faces and edges are the body's, in its history. A matrix that keeps lengths
/// carries the body's rounds ([`crate::blend_corner::moved_rounds`]).
pub fn transform_matrix(body: &Body, m: [[f64; 4]; 4]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "transform_matrix");
    if m.iter().flatten().any(|x| !x.is_finite()) {
        return Err(KernelError::Invalid("non-finite transform".into()));
    }
    if let Some(placed) = body.mesh_transformed(&m) {
        let history = History::identity(&placed);
        return placed.with_history(history, &[body]);
    }
    // SolidCraft's own sanity limit, checked before the motion reaches scx.
    if !crate::placement::within_coordinate_ceiling(body.scx()?, &m) {
        return Err(KernelError::CoordinateCeiling);
    }
    let sources = body.transformed_sources(m)?;
    let splits = body.transformed_split_lines(&m);
    // A rigid motion keeps what the body measured (its volume, face areas) and its display.
    if let Some(motion) = Rigid::of_matrix(&m)
        && let Some(lazy) = body.moved_lazily(motion, m)
    {
        let lazy = lazy.with_face_sources(sources).with_split_lines(splits).inherit_regularization_protection(body);
        return Ok(crate::blend_corner::moved_rounds(body, lazy, m));
    }
    let doc = scx_brep::Document::default();
    let mut draft = body.scx()?.edit();
    draft.transform(&crate::body::affine_of(&m), &doc).map_err(|e| KernelError::Invalid(format!("transform: {e}")))?;
    // A mirror swaps each face's sides. A solid's faces still face out of its material, but a
    // sheet's face has only its front (its surface's natural normal), which now faces the image
    // of its old back: turn the sheet faces over so each faces the image of the side it faced.
    let linear = [[m[0][0], m[0][1], m[0][2]], [m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]];
    let [a, b, c] = linear;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if det < 0.0 {
        let sheets: Vec<scx_brep::FaceId> =
            body.scx()?.faces().filter(|f| scx_brep::FaceSide::BOTH.iter().all(|&side| !f.shell(side).region().is_solid())).map(|f| f.id()).collect();
        if !sheets.is_empty() {
            draft.turn_over(&doc, &sheets).map_err(|e| KernelError::Failed(format!("transform: turning a mirrored sheet's faces over: {e}")))?;
        }
    }
    let (moved, _) = draft.finish(&doc).map_err(|e| KernelError::Failed(format!("transform: {e}")))?;
    let mut held = crate::scx::ScxBody::hold(moved);
    crate::scx::queries::keep_folds(body.scx_held()?, &mut held, &crate::body::affine_of(&m));
    let moved = Body::of_scx(held);
    let history = History::identity(&moved);
    let placed = moved.with_history(history, &[body])?;
    let placed = placed
        .with_color(body.color())
        .with_paint(body.paint().cloned())
        .with_face_sources(sources)
        .with_split_lines(splits)
        .inherit_regularization_protection(body);
    Ok(crate::blend_corner::moved_rounds(body, placed, m))
}

/// [`transform_matrix`] for showing a body where an assembly places it (world placement).
pub fn place_matrix(body: &Body, m: [[f64; 4]; 4]) -> Result<Body> {
    transform_matrix(body, m)
}

/// Rigid transform: rotate about `axis` through `origin` by `angle` radians, then translate.
pub fn transform(body: &Body, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    if !(translate.is_finite() && origin.is_finite() && angle.is_finite()) {
        return Err(KernelError::Invalid("non-finite transform".into()));
    }
    // Same motion as a matrix: rotate about the line through `origin`, then translate.
    let ax = if angle.abs() > 1e-12 { axis.normalized().ok_or_else(|| KernelError::Invalid("rotation axis".into()))? } else { Vec3::Z };
    let (c, s) = (angle.det_cos(), angle.det_sin());
    let t = 1.0 - c;
    let r = [
        [t * ax.x * ax.x + c, t * ax.x * ax.y + s * ax.z, t * ax.x * ax.z - s * ax.y],
        [t * ax.x * ax.y - s * ax.z, t * ax.y * ax.y + c, t * ax.y * ax.z + s * ax.x],
        [t * ax.x * ax.z + s * ax.y, t * ax.y * ax.z - s * ax.x, t * ax.z * ax.z + c],
    ];
    let ro = Vec3::new(
        r[0][0] * origin.x + r[1][0] * origin.y + r[2][0] * origin.z,
        r[0][1] * origin.x + r[1][1] * origin.y + r[2][1] * origin.z,
        r[0][2] * origin.x + r[1][2] * origin.y + r[2][2] * origin.z,
    );
    let tr = origin - ro + translate;
    let m = [[r[0][0], r[0][1], r[0][2], 0.0], [r[1][0], r[1][1], r[1][2], 0.0], [r[2][0], r[2][1], r[2][2], 0.0], [tr.x, tr.y, tr.z, 1.0]];
    transform_matrix(body, m)
}

/// Split a body with a plane: the parts on the positive and the negative side of the plane
/// (only the non-empty ones).
pub fn split_by_plane(body: &Body, plane: &solidcraft_values::Plane) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "split_by_plane");
    let mut out = Vec::new();
    for positive in [true, false] {
        out.extend(half_space_part(body, plane, positive)?);
    }
    Ok(out)
}

/// [`half_space`]'s part without the tool box: a body whose box lies wholly on one side of the
/// plane is answered without building it, after the same input checks and with the same identity
/// history (main's `half_space_part`, #34365).
pub fn half_space_part(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<Option<Body>> {
    let _span = solidcraft_profile::span("kernel", "half_space_part");
    let plan = half_box_plan(body, plane, positive)?;
    if let Some(on_kept_side) = wholly_on_one_side(body, plane, positive)? {
        let half = |positive| Ok(half_box(body, plane, positive)?.with_face_sources(None));
        if let Some((part, _)) = slab_cut(body, plane, positive, half)? {
            return Ok(Some(part));
        }
        return if on_kept_side { wholly_kept(body).map(Some) } else { Ok(None) };
    }
    boolean(body, &plan.build()?.with_face_sources(None), BoolOp::Intersect)
}

/// `body`, all of it on the kept side of a plane: its history is the intersection's, over the
/// body and the box, every face and edge the body's own, kept, and none of the box's (its own
/// history describes the step that built it, not this one).
fn wholly_kept(body: &Body) -> Result<Body> {
    let mut kept = <crate::history::History as crate::history::BodyHistory>::identity(body);
    kept.operands = 2;
    body.clone().with_history_counts(kept, &[(body.face_count(), body.edge_count()), (0, 0)])
}

/// The part of a body on one side of a plane (`None` when nothing is there), and the tool it is
/// cut with: the part is the body's intersection with [`half_box`] (the tool), whose history it
/// carries, over the body and the box. The box's face in the plane, the part's cut face, is its
/// start cap on the positive side and its end cap on the negative side.
pub fn half_space(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _span = solidcraft_profile::span("kernel", "half_space");
    // The box's own construction roles describe no face of the design: the cut face has none.
    let tool = half_box(body, plane, positive)?.with_face_sources(None);
    // A body whose box lies wholly on one side needs no boolean: all of it, or none, is kept.
    // Where a slab of it is past the plane after all, the boolean is asked first.
    if let Some(on_kept_side) = wholly_on_one_side(body, plane, positive)? {
        let half = |positive| Ok(half_box(body, plane, positive)?.with_face_sources(None));
        if let Some((part, tool)) = slab_cut(body, plane, positive, half)? {
            return Ok((Some(part), tool));
        }
        if !on_kept_side {
            return Ok((None, tool));
        }
        return Ok((Some(wholly_kept(body)?), tool));
    }
    // As any intersection ([`boolean`]): stopped by its watch, and what the body's faces stood
    // for (an imported face's identity, its split lines) carried onto the part (the tool's faces
    // stand for nothing).
    Ok((boolean(body, &tool, BoolOp::Intersect)?, tool))
}

/// [`half_space`] with a box sized from the body alone: its square covers the body around the
/// body's own centre and its depth reaches past the body's farthest point, so where the plane's
/// origin sits does not matter. A box beyond the build limit is refused with
/// [`KernelError::HalfSpaceOutOfRange`]. Revolve to a plane cuts with it; [`half_space`] keeps its box, so
/// a split's result does not change.
pub fn half_space_body_sized(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _span = solidcraft_profile::span("kernel", "half_space_body_sized");
    let tool = body_sized_half_box(body, plane, positive)?.with_face_sources(None);
    if let Some(on_kept_side) = wholly_on_one_side(body, plane, positive)? {
        let half = |positive| Ok(body_sized_half_box(body, plane, positive)?.with_face_sources(None));
        if let Some((part, tool)) = slab_cut(body, plane, positive, half)? {
            return Ok((Some(part), tool));
        }
        if !on_kept_side {
            return Ok((None, tool));
        }
        return Ok((Some(wholly_kept(body)?), tool));
    }
    Ok((boolean(body, &tool, BoolOp::Intersect)?, tool))
}

/// A box covering everything of `body` on one side of a plane, its start cap in the plane, sized
/// from the body alone (see [`half_space_body_sized`]).
fn body_sized_half_box(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<Body> {
    body.require_brep("split")?;
    let bb = body.exact_bounds()?;
    // The same plane, its origin moved to the body's centre seen along the normal.
    let frame = solidcraft_values::Plane { origin: plane.to_world(plane.to_local(bb.center())), ..*plane };
    let side = bb.diagonal() * 2.0;
    let reach = (bb.diagonal() + plane.height(bb.center()).abs()) * 2.0;
    if ![side, reach].iter().all(|&x| crate::build::build_parameter_in_range(x)) {
        return Err(KernelError::HalfSpaceOutOfRange);
    }
    let sq = solidcraft_values::Region2 {
        outer: solidcraft_values::Loop2::polygon(&[
            solidcraft_values::Vec2::new(-side, -side),
            solidcraft_values::Vec2::new(side, -side),
            solidcraft_values::Vec2::new(side, side),
            solidcraft_values::Vec2::new(-side, side),
        ]),
        holes: vec![],
    };
    let (lo, hi) = if positive { (0.0, reach) } else { (-reach, 0.0) };
    crate::build::extrude(&frame, std::slice::from_ref(&sq), lo, hi)?.pop().ok_or_else(|| KernelError::Failed("half space".into()))
}

/// The part of `body` inside the extruded section region. The prism is an auxiliary tool, so its
/// construction face roles are cleared before the intersection.
pub fn intersect_prism(
    body: &Body,
    plane: &solidcraft_values::Plane,
    region: &solidcraft_values::Region2,
    start: f64,
    end: f64,
) -> Result<Option<Body>> {
    let tool = crate::build::extrude_whole_sides(plane, std::slice::from_ref(region), start, end, &|_, _| false)?
        .pop()
        .ok_or_else(|| KernelError::Failed("section prism".into()))?
        .with_face_sources(None);
    boolean(body, &tool, BoolOp::Intersect)
}

/// `body` cut by every one of `planes` at once, keeping what lies on the side each normal points away from (the
/// side [`half_space`] keeps with `positive` false): one boolean with their common region, made of boxes, where
/// cutting plane by plane would be one each. Planes its box lies wholly behind are passed over, and none left is no
/// boolean. Also the region cut with (`None` when no plane cut).
pub fn behind_planes(body: &Body, planes: &[solidcraft_values::Plane]) -> Result<(Option<Body>, Option<Body>)> {
    let _span = solidcraft_profile::span("kernel", "behind_planes");
    let mut region: Option<Body> = None;
    for plane in planes {
        match wholly_on_one_side(body, plane, false)? {
            Some(true) => continue,
            Some(false) => return Ok((None, None)),
            None => {}
        }
        let side = half_box(body, plane, false)?;
        region = Some(match region {
            None => side,
            Some(r) => {
                crate::route::boolean(&r, &side, BoolOp::Intersect)?.ok_or_else(|| KernelError::Failed("the planes keep nothing in common".into()))?
            }
        });
    }
    let Some(region) = region else { return Ok((Some(body.clone()), None)) };
    let region = region.with_face_sources(None);
    Ok((crate::route::boolean(body, &region, BoolOp::Intersect)?, Some(region)))
}

/// The part of `body` on one side of `plane`, with the box it is cut with (`half` makes it for that
/// side), where [`wholly_on_one_side`] takes the body to lie on one side and yet a whole side of its
/// box is past the plane by more than two faces can be apart and touch: on a body over about 10 m a
/// billionth of its size is more than that, and hides a slab the kernel can hold (main's #32093).
/// `None` where the box leaves no such slab, and where either half does not stand, so the body
/// counts as on one side as before. Both halves are made whichever is asked for, so that the two
/// always tell the same: a slab cut off the body, or none.
///
/// # Errors
/// Work that was stopped: never taken for a body without a slab.
fn slab_cut(body: &Body, plane: &solidcraft_values::Plane, positive: bool, half: impl Fn(bool) -> Result<Body>) -> Result<Option<(Body, Body)>> {
    if body.is_surface() || !body.exact_bounds()?.half_space_leaves_slab(crate::measure::corner_levels(body, plane)?, body.tolerance()) {
        return Ok(None);
    }
    let part = |positive: bool| -> Result<Option<(Body, Body)>> {
        let made = half(positive).and_then(|tool| {
            let Some(part) = boolean(body, &tool, BoolOp::Intersect)? else { return Ok(None) };
            crate::validation::check_kept_since(&part, Some(body))?;
            Ok((part.measured_volume()? > 0.0).then_some((part, tool)))
        });
        if crate::watch::stopped() || crate::stop::current().is_some_and(|s| s.is_stopped()) {
            return Err(crate::watch::cancelled_error("split"));
        }
        Ok(made.unwrap_or(None))
    };
    let Some(cut) = part(positive)? else { return Ok(None) };
    Ok(part(!positive)?.map(|_| cut))
}

/// Whether `body`'s box lies wholly on the kept side of `plane` (`Some(true)`, the side its normal points to when
/// `positive`), wholly on the other (`Some(false)`), or across it (`None`). Within a billionth of the body's size of
/// the plane counts as on it: a body touching the plane is wholly on one side, as the boolean finds. On a large body
/// that can hide a slab the boolean would cut off, which [`slab_cut`] looks for.
fn wholly_on_one_side(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<Option<bool>> {
    let b = body.exact_bounds()?;
    let [lo, hi] = crate::measure::box_levels(body, plane)?;
    let tol = 1e-9 * (1.0 + b.diagonal());
    if !(lo.is_finite() && hi.is_finite()) {
        return Ok(None);
    }
    let (above, below) = (lo >= -tol, hi <= tol);
    Ok(match (above, below) {
        (true, false) => Some(positive),
        (false, true) => Some(!positive),
        _ => None,
    })
}

/// A box covering everything of `body` on one side of a plane, its start cap in the plane.
pub(crate) fn half_box(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<Body> {
    half_box_plan(body, plane, positive)?.build()
}

/// [`half_box`]'s extrusion, its inputs checked, not built yet.
struct HalfBoxPlan {
    plane: solidcraft_values::Plane,
    square: solidcraft_values::Region2,
    ends: (f64, f64),
}

#[cfg(test)]
thread_local! {
    static HALF_BOX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What `f` gives, and how many half boxes it built.
#[cfg(test)]
pub(crate) fn half_box_builds_during<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = HALF_BOX_BUILDS.with(std::cell::Cell::get);
    let out = f();
    (out, HALF_BOX_BUILDS.with(std::cell::Cell::get) - before)
}

impl HalfBoxPlan {
    fn build(&self) -> Result<Body> {
        #[cfg(test)]
        HALF_BOX_BUILDS.with(|c| c.set(c.get() + 1));
        crate::build::extrude(&self.plane, std::slice::from_ref(&self.square), self.ends.0, self.ends.1)?
            .pop()
            .ok_or_else(|| KernelError::Failed("half space".into()))
    }
}

fn half_box_plan(body: &Body, plane: &solidcraft_values::Plane, positive: bool) -> Result<HalfBoxPlan> {
    body.require_brep("split")?;
    let bb = body.exact_bounds()?;
    let reach = (bb.diagonal() + plane.origin.dist(bb.center())) * 2.0 + body.size();
    let c = plane.to_local(bb.center());
    let sq = solidcraft_values::Region2 {
        outer: solidcraft_values::Loop2::polygon(&[
            solidcraft_values::Vec2::new(c.x - reach, c.y - reach),
            solidcraft_values::Vec2::new(c.x + reach, c.y - reach),
            solidcraft_values::Vec2::new(c.x + reach, c.y + reach),
            solidcraft_values::Vec2::new(c.x - reach, c.y + reach),
        ]),
        holes: vec![],
    };
    let (lo, hi) = if positive { (0.0, reach) } else { (-reach, 0.0) };
    crate::build::check_extrude_inputs(plane, std::slice::from_ref(&sq), lo, hi)?;
    crate::build::region_ok(&sq)?;
    Ok(HalfBoxPlan { plane: *plane, square: sq, ends: (lo, hi) })
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod placement_tests;

pub use solidcraft_kernel_api::EndChamfer;

/// A thread's end chamfered ([`EndChamfer`]): `body` cut by the ring of material beyond the
/// chamfer's cone, the cone through the circle `distance` in from the crest on the end face (out
/// from it in a bore) and the circle `depth` down the crest's wall. The ring is the cone's
/// section turned a whole turn about the axis (`scx_make::revolve`) and cut from the body
/// (`scx_boolean`). Past the end face it reaches half the depth out (a free end has nothing
/// there); down the wall it runs a quarter of the depth past the crest, short of `wall`, so the
/// teeth past the crest's circle are cut through and nothing past the wall is touched.
///
/// # Errors
/// Sizes not positive and finite, a cone that reaches the axis, a wall no deeper than the
/// chamfer, and what the revolve and the cut refuse; a cut that leaves nothing.
pub fn chamfer_end(body: &Body, end: &EndChamfer) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "chamfer_end");
    let ok = |x: f64| x.is_finite() && x > 1e-6 && x < 1e6;
    if !(ok(end.radius) && ok(end.distance) && ok(end.depth)) || !(end.centre.is_finite() && end.axis.is_finite()) || end.wall.is_nan() {
        return Err(KernelError::Invalid("a chamfered end's radius, distance and depth must be positive".into()));
    }
    if !(end.wall > end.depth) {
        return Err(KernelError::TooLarge("the chamfer runs past the thread's wall".into()));
    }
    let k = end.axis.normalized().ok_or_else(|| KernelError::Invalid("a chamfered end's axis has no direction".into()))?;
    let u = k.cross(if k.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) });
    let u = u.normalized().ok_or_else(|| KernelError::Invalid("a chamfered end's axis has no direction".into()))?;
    // In the plane through the axis: x radial, y out of the part along the axis from the end.
    let plane = solidcraft_values::Plane { origin: end.centre, x: u, y: k };
    let slope = end.distance / end.depth;
    let deep = (1.25_f64 * end.depth).min(end.depth + 0.5 * (end.wall - end.depth));
    let pts = if end.bore {
        // The cone opens out of the part: its radius `foot + y slope`; the hole is empty inside.
        let foot = end.radius + end.distance;
        let low = foot - deep * slope;
        let out = 0.5 * end.depth;
        if !(low > 1e-6) {
            return Err(KernelError::TooLarge("the chamfer's cone reaches the thread's axis".into()));
        }
        let inner = 0.5 * low;
        [Vec2::new(foot + out * slope, out), Vec2::new(low, -deep), Vec2::new(inner, -deep), Vec2::new(inner, out)]
    } else {
        // The cone narrows out of the part: its radius `foot - y slope`; nothing lies outside
        // the crest's circle but the teeth.
        let foot = end.radius - end.distance;
        if !(foot > 1e-6) {
            return Err(KernelError::TooLarge("the chamfer's cone reaches the thread's axis".into()));
        }
        let out = (0.5_f64 * end.depth).min(0.5 * foot / slope);
        let high = foot + deep * slope;
        let outer = high + end.distance + 0.1 * end.radius;
        [Vec2::new(foot - out * slope, out), Vec2::new(high, -deep), Vec2::new(outer, -deep), Vec2::new(outer, out)]
    };
    let region = solidcraft_values::Region2 { outer: solidcraft_values::Loop2::polygon(&pts), holes: Vec::new() };
    let mut ring = crate::build::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU)?;
    let ring = ring.pop().ok_or_else(|| KernelError::Failed("a chamfered end: the cone's ring was not made".into()))?;
    boolean(body, &ring, BoolOp::Cut)?.ok_or_else(|| KernelError::TooLarge("the chamfer removed everything".into()))
}

/// Whether the material of the B-rep solids `parts`, already placed in one frame, is its own
/// mirror image in the plane through `origin` square to `normal`: the parts joined, less their
/// mirror image ([`transform_matrix`] by the reflection), leaves nothing (`scx_boolean`). A
/// reflection keeps volume, so one difference is enough. `Ok(None)` for no parts or a plane
/// that is not one; a mesh body is refused.
pub fn mirror_symmetric(parts: &[&Body], origin: Vec3, normal: Vec3) -> Result<Option<bool>> {
    let Some(n) = normal.normalized().filter(|_| origin.is_finite()) else { return Ok(None) };
    if parts.is_empty() {
        return Ok(None);
    }
    if parts.iter().any(|b| b.is_mesh()) {
        return Err(KernelError::Invalid("a mesh body has no exact symmetry".into()));
    }
    let whole = match parts {
        [one] => (*one).clone(),
        _ => union_all(parts)?,
    };
    // x - 2 ((x - o)·n) n: the linear part I - 2 n nᵀ (symmetric, so its columns are its
    // rows), the shift 2 (o·n) n, as column-major columns.
    let d = 2.0 * origin.dot(n);
    let column = |i: usize, ni: f64| {
        let e = |j: usize| f64::from(u8::from(i == j));
        [e(0) - 2.0 * ni * n.x, e(1) - 2.0 * ni * n.y, e(2) - 2.0 * ni * n.z, 0.0]
    };
    let m = [column(0, n.x), column(1, n.y), column(2, n.z), [d * n.x, d * n.y, d * n.z, 1.0]];
    let image = transform_matrix(&whole, m)?;
    Ok(Some(boolean(&whole, &image, BoolOp::Cut)?.is_none()))
}
