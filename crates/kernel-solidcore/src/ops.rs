//! Operations on bodies: booleans, placements and splits by a plane, through SMLib. Bodies apart
//! from each other join without any intersection work, their records side by side.

use crate::placement::Rigid;
use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcore_record::brep::part;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{BodyHistory, History};
use crate::{KernelError, Result, guard};

pub use solidcraft_kernel_api::BoolOp;

/// Boolean of two bodies in SMLib. The result may be empty (`Ok(None)`) for a cut that removes
/// everything or an intersection of disjoint bodies. A result SMLib's check refuses is an error.
///
/// The result carries its exact history ([`Body::history`]) over the operands `[a, b]`, from
/// SMLib's own tags, or none where a body's order cannot be matched to SMLib's. A cut by a tool
/// apart from the body is the body itself (its faces and edges kept), and their intersection empty.
pub fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    // Stopped by its watch (an agent's request cancelled while it computes, #1989): no more
    // booleans. One SMLib already runs to its end.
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
        let r = with_seams(&[a, b], |on| {
            let [a, b] = on else { return Err(KernelError::Internal("a boolean of other than two bodies".into())) };
            let made = guard("SMLib boolean", || crate::smlib_boolean::smlib_boolean(a, b, op))?;
            Ok(made.map(|body| crease_flips_cut(body, a, b)))
        });
        with_operand_roles(a, b, op, r)
    })
}

/// What `run` makes of `bodies`, each closed free-form face that lost its seam given one first
/// ([`crate::tolerance_heal::with_missing_seams`]), its history over the bodies as they were given.
fn with_seams(bodies: &[&Body], run: impl FnOnce(&[&Body]) -> Result<Option<Body>>) -> Result<Option<Body>> {
    let seamed = bodies.iter().map(|b| crate::tolerance_heal::with_missing_seams(b)).collect::<Result<Vec<_>>>()?;
    if seamed.iter().all(Option::is_none) {
        return run(bodies);
    }
    let on: Vec<&Body> = seamed.iter().zip(bodies).map(|(s, b)| s.as_ref().unwrap_or(b)).collect();
    let Some(mut made) = run(&on)? else { return Ok(None) };
    let mut counts = crate::record::counts(&on);
    for (k, s) in seamed.iter().enumerate() {
        let (Some(s), Some(b), Some(count)) = (s, bodies.get(k), counts.get_mut(k)) else { continue };
        *count = (b.face_count(), b.edge_count());
        let h = crate::boolean_record::through(&made, k, s.history());
        made = made.with_checked_history(h, &counts);
    }
    Ok(Some(made))
}

/// `body` cut by `tools` one after the other: what each left, up to the first that left nothing
/// (`None`). Each cut is made by `cut`, which is [`boolean`] or a call that ends in it, and the
/// answers are those of calling it for one tool at a time; the checks between the cuts of a part
/// with a ball face run beside each other.
///
/// # Errors
/// The first cut that fails.
pub fn cut_in_turn(body: &Body, tools: &[&Body], cut: &dyn Fn(&Body, &Body) -> Result<Option<Body>>) -> Result<Vec<Option<Body>>> {
    crate::smlib_boolean::cut_in_turn(body, tools, cut)
}

/// A boolean's result with each edge cut where its crease turns over
/// ([`crate::blend::split_crease_flips`]: two tubes mitred, tangent at two points of the mitre),
/// its history over `[a, b]`; the result as it is where no edge turns over or the cut fails
/// (it only adds vertices on edges, which the result is whole without).
fn crease_flips_cut(body: Body, a: &Body, b: &Body) -> Body {
    match crate::blend::split_crease_flips(&body, &[a, b]) {
        Ok(Some(cut)) => cut,
        Ok(None) => body,
        Err(e) => {
            log::debug!("boolean: edges left whole where their crease turns over: {e}");
            body
        }
    }
}

/// The union of `bodies` (at least one) in one SMLib call, each body taking part in about
/// log2(n) of its unions, the result checked once. A result SMLib's check refuses is an error.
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
        let body = with_seams(bodies, |on| guard("SMLib union", || crate::smlib_boolean::smlib_union_all(on)).map(Some))?
            .ok_or_else(|| KernelError::Internal("a union left nothing".into()))?;
        with_union_roles(body, bodies)
    })
}

/// `body`, the union of `bodies`, with what solidcore's union keeps on its result beside the
/// shape, read from the operands and the result's history: the lines their faces were split
/// along on purpose, imported faces' identities and the planar construction roles on supports
/// the result kept.
pub(crate) fn with_union_roles(body: Body, bodies: &[&Body]) -> Result<Body> {
    carry_imported_sources(body.inherit_split_lines(bodies), bodies, |_| true).with_preserved_union_planar_sources(bodies)
}

/// Whether the material of the B-rep solids `parts`, already placed in one frame, is its own
/// mirror image in the plane through `origin` square to `normal`
/// ([`solidcore_ops::symmetry::mirror_symmetric`]). A mesh body is refused.
pub fn mirror_symmetric(parts: &[&Body], origin: Vec3, normal: Vec3) -> Result<bool> {
    const WHAT: &str = "mirror symmetry";
    let failed = |e| crate::body::ops_failure(WHAT, e);
    let copies = parts
        .iter()
        .map(|b| {
            let form = b.ops_body_result(WHAT, || KernelError::Invalid("a mesh body has no exact symmetry".into()))?;
            form.0.copy().map_err(failed)
        })
        .collect::<Result<Vec<_>>>()?;
    solidcraft_smlib::start();
    solidcore_ops::symmetry::mirror_symmetric(copies, [origin.x, origin.y, origin.z], [normal.x, normal.y, normal.z]).map_err(failed)
}

/// Whether B-rep bodies `a` and `b` are apart: their exact boxes, each grown by twice its
/// record's tolerance (as [`union_apart`] takes them), do not meet. Never for a mesh body. The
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
    let (ba, exact_a) = a.conservative_bounds()?;
    let (bb, exact_b) = b.conservative_bounds()?;
    let ga = ba.inflated(2.0 * a.tolerance());
    let gb = bb.inflated(2.0 * b.tolerance());
    if !ga.meets(&gb) {
        return Ok(true);
    }
    if exact_a && exact_b {
        return Ok(false);
    }
    let ga = if exact_a { ga } else { a.exact_bounds()?.inflated(2.0 * a.tolerance()) };
    let gb = if exact_b { gb } else { b.exact_bounds()?.inflated(2.0 * b.tolerance()) };
    Ok(!ga.meets(&gb))
}

/// A boolean's result with what its operands' faces stood for carried over: regularization
/// protection, the lines they were split along on purpose, exact imported face identities carried
/// through [`Body::history`], and the planar construction and shell roles on supports it kept.
pub(crate) fn with_operand_roles(a: &Body, b: &Body, op: BoolOp, r: Result<Option<Body>>) -> Result<Option<Body>> {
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
pub(crate) fn carry_imported_sources(body: Body, operands: &[&Body], allowed: impl Fn(usize) -> bool) -> Body {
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
    union_apart_with(bodies, join_apart)
}

/// [`union_apart`], the bodies found apart joined by `join` (solidcore's is [`join_apart`]; the
/// router asks a registered kernel first).
pub fn union_apart_with(bodies: &[Body], join: impl FnOnce(&[Body]) -> Result<Option<Body>>) -> Result<Option<Body>> {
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
        let mut entries = grown_bounds(bodies)?;
        let mut candidates: Vec<(usize, usize)> = Vec::new();
        if any_two_meet_pairs(&entries, &mut candidates) {
            return Ok(None);
        }
        if !candidates.is_empty() {
            // Only conservative (rotated-template) boxes overlapped: upgrade just those bodies to
            // exact tight bounds and re-check the colliding pairs.
            let mut to_upgrade: Vec<usize> = Vec::new();
            for &(i, j) in &candidates {
                if !entries[i].1 {
                    to_upgrade.push(i);
                }
                if !entries[j].1 {
                    to_upgrade.push(j);
                }
            }
            to_upgrade.sort_unstable();
            to_upgrade.dedup();
            if to_upgrade.len() > 1 {
                let upgraded: Vec<solidcraft_geom::Aabb3> = crate::par::map_on_threads(&to_upgrade, 16, |&idx| {
                    let b = &bodies[idx];
                    b.exact_bounds().map(|bb| bb.inflated(2.0 * b.tolerance()))
                })
                .into_iter()
                .map(|r| r.unwrap_or_else(|| Err(KernelError::Internal("parallel bounds worker failed".into()))))
                .collect::<Result<Vec<_>>>()?;
                for (idx, bb) in to_upgrade.into_iter().zip(upgraded) {
                    entries[idx] = (bb, true);
                }
            } else {
                for idx in to_upgrade {
                    let b = &bodies[idx];
                    entries[idx] = (b.exact_bounds()?.inflated(2.0 * b.tolerance()), true);
                }
            }
            if candidates.iter().any(|&(i, j)| entries[i].0.meets(&entries[j].0)) {
                return Ok(None);
            }
        }
        join(bodies)
    })
}

/// Each body's [`Body::conservative_bounds`] grown by twice its tolerance, in body order, as
/// [`union_apart`] compares them; the first error in body order. Copies of one template share
/// one bounds cell, so they go on threads only when more than one cell is still to measure, in
/// the order of [`cold_cells_first`].
pub(crate) fn grown_bounds(bodies: &[Body]) -> Result<Vec<(solidcraft_geom::Aabb3, bool)>> {
    let grown = |b: &Body| b.conservative_bounds().map(|(bb, exact)| (bb.inflated(2.0 * b.tolerance()), exact));
    let (order, cells) = cold_cells_first(bodies);
    if cells < 2 {
        return bodies.iter().map(grown).collect();
    }
    let measured = crate::par::map_on_threads(&order, 16, |&i| bodies.get(i).map(grown));
    let mut done: Vec<(usize, Option<Option<Result<_>>>)> = order.into_iter().zip(measured).collect();
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r.flatten().unwrap_or_else(|| Err(KernelError::Internal("parallel bounds worker failed".into())))).collect()
}

/// The order in which threads that pull items in turn measure `bodies`' boxes: first one body
/// per bounds cell still to measure, then the rest, each part in body order; and the number of
/// such cells. Copies of one template share its cell (#28853): in body order every thread took a
/// copy of the first template and waited on its cell, so the templates were measured one after
/// another. The order changes only who waits: each body's box is the same.
pub(crate) fn cold_cells_first(bodies: &[Body]) -> (Vec<usize>, usize) {
    let mut seen = std::collections::BTreeSet::new();
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for (i, b) in bodies.iter().enumerate() {
        match b.cold_bounds_key() {
            Some(cell) if seen.insert(cell) => first.push(i),
            _ => rest.push(i),
        }
    }
    let cells = first.len();
    first.extend(rest);
    (first, cells)
}

/// A box of points guaranteed to lie on B-rep body `x`: its vertices, exact world-space extrema
/// of full-circle/full-ellipse edges (regardless of seam angle), and sampled interior points on
/// its other curved edges, so cylinders/revolved solids whose vertices all sit on one seam line
/// still have a full 3D inner box. Strictly inside the body's exact box, and reads pending lazy
/// rigid moves directly from their source record without materializing the moved record. `None`
/// for a body another kernel holds (no record is read for it).
pub(crate) fn inner_box(x: &Body) -> Option<solidcraft_geom::Aabb3> {
    use solidcore_record::brep::Curve;
    // Another kernel's body gives no record to read for it: its box alone says where it is.
    if x.held_body().is_some() && x.own().is_none() {
        return None;
    }
    let target = x.own().unwrap_or(x);
    let (rec, motion) = match target.record.lazy().filter(|_| target.record.pending()) {
        Some(lazy) => (lazy.source(), Some(lazy.motion())),
        None => (x.kernel_record(), None),
    };
    let map_point = |p: [f64; 3]| -> Vec3 {
        crate::body::v3(match motion {
            Some(m) => m.point(p),
            None => p,
        })
    };
    let map_dir = |d: [f64; 3]| -> Vec3 {
        crate::body::v3(match motion {
            Some(m) => m.direction(d),
            None => d,
        })
    };
    let mut b = solidcraft_geom::Aabb3::EMPTY;
    for v in &rec.vertices {
        let p = map_point(v.point);
        if p.is_finite() {
            b.add(p);
        }
    }
    let samples: u32 = if rec.edges.len() <= 256 { 8 } else { 4 };
    for e in &rec.edges {
        let [t0, t1] = e.interval;
        if !(t0.is_finite() && t1.is_finite()) {
            continue;
        }
        match e.parameters() {
            Curve::Line { .. } => {}
            Curve::Circle { frame, radius } if (t1 - t0).abs() >= std::f64::consts::TAU - 1e-6 => {
                add_full_conic_extrema(&mut b, map_point(frame.origin), map_dir(frame.x_axis) * *radius, map_dir(frame.y_axis) * *radius);
            }
            Curve::Ellipse { frame, radii } if (t1 - t0).abs() >= std::f64::consts::TAU - 1e-6 => {
                add_full_conic_extrema(&mut b, map_point(frame.origin), map_dir(frame.x_axis) * radii[0], map_dir(frame.y_axis) * radii[1]);
            }
            curve => {
                if let Ok(eval) = solidcore_ops::eval_curve::ExactCurve::read(curve) {
                    for i in 1..samples {
                        if let Some(p) = eval.point(t0 + (t1 - t0) * f64::from(i) / f64::from(samples)) {
                            let p = map_point([p.x, p.y, p.z]);
                            if p.is_finite() {
                                b.add(p);
                            }
                        }
                    }
                }
            }
        }
    }
    (!b.is_empty()).then_some(b)
}

/// Add the exact world-space X/Y/Z extremum points of a full circle or ellipse
/// `p(θ) = o + u cos θ + v sin θ` to `b`. Every added point lies on the curve itself.
fn add_full_conic_extrema(b: &mut solidcraft_geom::Aabb3, o: Vec3, u: Vec3, v: Vec3) {
    for (a, c) in [(u.x, v.x), (u.y, v.y), (u.z, v.z)] {
        let m = a.abs().max(c.abs());
        let len = if m == 0.0 || !m.is_finite() {
            m
        } else {
            let (x, y) = (a / m, c / m);
            m * (x * x + y * y).sqrt()
        };
        if len > 1e-12 && len.is_finite() {
            let d = u * (a / len) + v * (c / len);
            let p1 = o + d;
            let p2 = o - d;
            if p1.is_finite() {
                b.add(p1);
            }
            if p2.is_finite() {
                b.add(p2);
            }
        }
    }
}

/// [`inner_box`] grown by twice the body's record tolerance (as its exact box is in [`apart`] and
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

/// Sweep `entries` (`(grown_box, is_exact)`) along x. Returns `true` immediately when two exact
/// boxes meet; otherwise records every meeting pair involving at least one conservative box in
/// `non_exact_pairs` and returns `false`.
fn any_two_meet_pairs(entries: &[(solidcraft_geom::Aabb3, bool)], non_exact_pairs: &mut Vec<(usize, usize)>) -> bool {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&i, &j| entries.get(i).map(|e| e.0.min.x).unwrap_or(0.0).total_cmp(&entries.get(j).map(|e| e.0.min.x).unwrap_or(0.0)));
    for (k, &i) in order.iter().enumerate() {
        let Some(&(a, exact_a)) = entries.get(i) else { continue };
        for &j in order.iter().skip(k + 1) {
            let Some(&(b, exact_b)) = entries.get(j) else { continue };
            if b.min.x > a.max.x {
                break;
            }
            if a.meets(&b) {
                if exact_a && exact_b {
                    return true;
                }
                non_exact_pairs.push((i, j));
            }
        }
    }
    false
}

/// Candidate index pairs `[a, b]` (`a < b`) of `pieces` whose exact bounding boxes (each grown
/// by its record tolerance) meet, swept along x. Pieces whose exact bounds are unavailable or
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
    let (joined, history) = joined(bodies)?;
    let counts: Vec<(usize, usize)> = bodies.iter().map(|b| (b.face_count(), b.edge_count())).collect();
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

/// The records of `bodies` side by side, as one body, and its history over them. A face built fast
/// stays unchecked: a join copies its stated bound and proves nothing.
fn joined(bodies: &[Body]) -> Result<(Body, History)> {
    let records: Vec<&solidcore_record::brep::Brep> = bodies.iter().map(|b| b.kernel_record().as_ref()).collect();
    let part = part::compound(&records).map_err(|e| KernelError::Failed(format!("pieces: {e}")))?;
    // Each face's source, numbered as `compound` numbers the inputs: one after another.
    let sources: Vec<Option<crate::FaceSource>> =
        bodies.iter().flat_map(|b| (0..b.face_count()).map(move |f| b.face_sources().and_then(|s| s.get(f)).cloned().flatten())).collect();
    let mapped = bodies
        .iter()
        .any(|b| b.face_sources().is_some())
        .then(|| std::sync::Arc::new(part.faces.iter().map(|&f| sources.get(f as usize).cloned().flatten()).collect::<Vec<_>>()));
    let counts: Vec<(usize, usize)> = bodies.iter().map(|b| (b.face_count(), b.edge_count())).collect();
    let history = crate::history::of_part(&part, &counts);
    let unchecked = crate::rigor::unchecked_from(&history, &bodies.iter().collect::<Vec<_>>());
    let mut body = Body::from_smlib_record_unchecked(part.brep, unchecked)?.with_face_sources(mapped);
    body.regularization_protected = bodies.iter().any(|b| b.regularization_protected);
    Ok((body, history))
}

/// Affine transform by a column-major 4x4 matrix (rotations, translations, reflections,
/// scalings). A rigid motion moves the record itself, every parameter and index as it was, and
/// so does a scaling or shear of a body of planes, splines, lines and conics (its planes stay
/// planes, a circle becomes an ellipse); any other matrix or body goes through SMLib's transform.
/// Either way the result's faces and edges are the body's, in its history. A matrix that keeps
/// lengths carries the body's rounds ([`crate::blend_corner::moved_rounds`]).
pub fn transform_matrix(body: &Body, m: [[f64; 4]; 4]) -> Result<Body> {
    let moved = transformed_by(body, m)?;
    // A sweep that may fold back through itself says so wherever it is used (#38767).
    Ok(match crate::validation::Unchecked::moved(body) {
        Some(swept) => Body { unchecked: Some(std::sync::Arc::new(swept)), ..moved },
        None => moved,
    })
}

/// [`transform_matrix`], what `body`'s own steps left for its check not carried over.
fn transformed_by(body: &Body, m: [[f64; 4]; 4]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "transform_matrix");
    if m.iter().flatten().any(|x| !x.is_finite()) {
        return Err(KernelError::Invalid("non-finite transform".into()));
    }
    if let Some(placed) = body.mesh_transformed(&m) {
        let history = History::identity(&placed);
        return placed.with_history(history, &[body]);
    }
    let sources = body.transformed_sources(m)?;
    let splits = body.transformed_split_lines(&m);
    // A rigid motion the record is sure to move exactly by: moved when first read, so a part
    // placed many times keeps one record until a placement's own geometry is needed.
    if let Some(motion) = Rigid::of_matrix(&m)
        && let Some(lazy) = body.moved_lazily(motion, m)
    {
        let lazy = lazy.with_face_sources(sources).with_split_lines(splits).inherit_regularization_protection(body);
        return Ok(crate::blend_corner::moved_rounds(body, lazy, m));
    }
    // Another kernel's body (not solidcore's own form behind the loopback): mapped by that
    // kernel, when it gives the result, so no record of it is made.
    let held = if body.own().is_none()
        && let Some(h) = body.held_body()
        && let Some(made) = h.transformed(m)
    {
        Some(crate::adopt::made_of(made.map_err(KernelError::from)?, &[body])?)
    } else {
        None
    };
    // Work held to one kernel does not take the body over to solidcore by moving its record.
    if held.is_none()
        && body.own().is_none()
        && let Some(h) = body.held_body()
        && solidcraft_kernel_api::asked::held_to().is_some()
    {
        return Err(KernelError::Refused { op: "transform".into(), kernel: h.backend().0.into(), why: "does not take it".into() });
    }
    let exact = match Rigid::of_matrix(&m) {
        _ if held.is_some() => None,
        // (a body with a blend by its definition is moved by the kernel, the definition with it)
        Some(motion) => crate::placement::moved(body.kernel_record(), &motion),
        None => crate::placement::mapped(body.kernel_record(), &m),
    };
    let (placed, sources, paint) = match exact {
        Some(record) => {
            let moved = Body::from_record(record)?;
            let history = History::identity(&moved);
            (moved.with_history(history, &[body])?, sources, body.paint().cloned())
        }
        None => {
            // SMLib numbers the moved body's faces afresh: each face's source and paint follow it
            // by the history (a face whose origin is not known keeps no source; with no history
            // the paint stays as it was). A mirror image of planes and splines is the record
            // reflected, numbered again in canonical order: no SMLib body, and no trim curve of
            // any face made again (which took minutes for a sheet of a few thousand faces).
            let placed = match held.map_or_else(|| crate::placement::reflected(body.kernel_record(), &m).map(Err), |h| Some(Ok(h))) {
                Some(Ok(held)) => held,
                Some(Err(part)) => {
                    let history = crate::history::of_part(&part, &[(body.face_count(), body.edge_count())]);
                    Body::from_record(part.brep)?.with_history(history, &[body])?
                }
                None => transformed(body, &m)?,
            };
            let origin: Vec<Option<usize>> = (0..placed.face_count()).map(|f| moved_from(placed.history(), f)).collect();
            let sources = sources.map(|s| std::sync::Arc::new(origin.iter().map(|o| o.and_then(|j| s.get(j).cloned().flatten())).collect()));
            let paint = body.paint().cloned().map(|mut p| {
                if placed.history().is_none() {
                    return p;
                }
                p.faces = p
                    .faces
                    .iter()
                    .flat_map(|fp| {
                        origin.iter().enumerate().filter(|(_, o)| **o == Some(fp.face)).map(|(face, _)| crate::FacePaint { face, ..fp.clone() })
                    })
                    .collect();
                p
            });
            (placed, sources, paint)
        }
    };
    let placed =
        placed.with_color(body.color()).with_paint(paint).with_face_sources(sources).with_split_lines(splits).inherit_regularization_protection(body);
    Ok(crate::blend_corner::moved_rounds(body, placed, m))
}

/// The face of the operand that face `f` of a moved body is, by the move's history.
fn moved_from(history: Option<&History>, f: usize) -> Option<usize> {
    match history?.faces.get(f)?.origins.as_slice() {
        [crate::history::FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    }
}

/// `body` moved by a matrix that is not a rigid motion, in SMLib, its history from SMLib's tags.
fn transformed(body: &Body, m: &[[f64; 4]; 4]) -> Result<Body> {
    let failed = |what: &str, e: solidcraft_smlib::Error| crate::smlib_error(format!("SMLib transform: {what}"), e);
    let (handle, order) = crate::native::smlib_operand_ordered(body)?;
    let moved = handle.tagged(0).map_err(|e| failed("tag", e))?.transformed(m).map_err(|e| failed("operation", e))?;
    let (result, result_order) = crate::native::body_from_smlib_ordered(&moved)?;
    let history = match (order, result_order) {
        (Some(o), Some(r)) => moved.history().ok().and_then(|h| h.history(&[o], &r).ok()),
        _ => None,
    };
    Ok(result.with_checked_history(history, &[(body.face_count(), body.edge_count())]))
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
pub fn split_by_plane(body: &Body, plane: &solidcore_record::Plane) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "split_by_plane");
    let mut out = Vec::new();
    for positive in [true, false] {
        out.extend(half_space_part(body, plane, positive)?);
    }
    Ok(out)
}

/// The part of a body on one side of a plane (`None` when nothing is there), without returning the
/// auxiliary half-space box. A body whose box lies wholly on one side skips building that box
/// while keeping the same input checks and identity history as [`half_space`].
pub fn half_space_part(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<Option<Body>> {
    half_space_part_with(body, plane, positive, |body, tool| boolean(body, tool, BoolOp::Intersect))
}

/// [`half_space_part`], the body's intersection with the box made by `intersect` (the router's
/// boolean, for a body another kernel holds: that kernel makes it).
pub fn half_space_part_with(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    intersect: impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<Option<Body>> {
    let _span = solidcraft_profile::span("kernel", "half_space_part");
    let plan = half_box_plan(body, plane, positive)?;
    half_space_cut_part(body, plane, positive, &plan, intersect)
}

/// The part of a body on one side of a plane (`None` when nothing is there), and the tool it is
/// cut with: the part is the body's intersection with [`half_box`] (the tool), whose history it
/// carries, over the body and the box. The box's face in the plane, the part's cut face, is its
/// start cap on the positive side and its end cap on the negative side.
pub fn half_space(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    half_space_with(body, plane, positive, |body, tool| boolean(body, tool, BoolOp::Intersect))
}

/// [`half_space`], the body's intersection with the box made by `intersect` (the router's
/// boolean, for a body another kernel holds: that kernel makes it).
pub fn half_space_with(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    intersect: impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<(Option<Body>, Body)> {
    let _span = solidcraft_profile::span("kernel", "half_space");
    half_space_cut(body, plane, positive, |positive| half_box(body, plane, positive), intersect)
}

/// [`half_space`] with a box sized from the body alone: its square covers the body around the
/// body's own centre and its depth reaches past the body's farthest point, so where the plane's
/// origin sits does not matter. A box beyond the build limit is refused with
/// [`KernelError::HalfSpaceOutOfRange`]. Revolve to a plane cuts with it; [`half_space`] keeps its
/// box, so a split's result does not change.
pub fn half_space_body_sized(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    half_space_body_sized_with(body, plane, positive, |body, tool| boolean(body, tool, BoolOp::Intersect))
}

/// [`half_space_body_sized`], the body's intersection with the box made by `intersect` (the
/// router's boolean, for a body another kernel holds: that kernel makes it).
pub fn half_space_body_sized_with(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    intersect: impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<(Option<Body>, Body)> {
    let _span = solidcraft_profile::span("kernel", "half_space_body_sized");
    half_space_cut(body, plane, positive, |positive| body_sized_half_box(body, plane, positive), intersect)
}

/// The kept side when `body` lies wholly on one side of `plane`, carrying the same 2-operand
/// identity provenance over operand 0 as [`half_space_cut`] without needing the box body.
fn half_space_wholly_on_kept_side(body: &Body) -> Result<Body> {
    let mut kept = <crate::history::History as crate::history::BodyHistory>::identity(body);
    kept.operands = 2;
    body.clone().with_history_counts(kept, &[(body.face_count(), body.edge_count()), (0, 0)])
}

/// [`half_space_cut`] when the caller discards the auxiliary box: validates `plan` inputs up front
/// and skips sweeping the box when `body`'s bounds lie wholly on one side of `plane`.
fn half_space_cut_part(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    plan: &HalfBoxPlan,
    intersect: impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<Option<Body>> {
    if let Some(on_kept_side) = wholly_on_one_side(body, plane, positive)? {
        let half = |positive| Ok(half_box_plan(body, plane, positive)?.build()?.with_face_sources(None));
        if let Some((part, _)) = slab_cut(body, plane, positive, half, &intersect)? {
            return Ok(Some(part));
        }
        return if on_kept_side { Ok(Some(half_space_wholly_on_kept_side(body)?)) } else { Ok(None) };
    }
    let tool = plan.build()?.with_face_sources(None);
    intersect(body, &tool)
}

/// The part of `body` on one side of `plane`, cut with the box `half` makes for that side
/// ([`half_box`] or [`body_sized_half_box`]), intersected by `intersect`.
fn half_space_cut(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    half: impl Fn(bool) -> Result<Body>,
    intersect: impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<(Option<Body>, Body)> {
    // The box's own construction roles describe no face of the design: the cut face has none.
    let half = |positive| Ok(half(positive)?.with_face_sources(None));
    let tool = half(positive)?;
    // A body whose box lies wholly on one side needs no boolean: all of it, or none, is kept.
    // Where a slab of it is past the plane after all, the boolean is asked first.
    if let Some(on_kept_side) = wholly_on_one_side(body, plane, positive)? {
        if let Some(cut) = slab_cut(body, plane, positive, half, &intersect)? {
            return Ok((Some(cut.0), cut.1));
        }
        if !on_kept_side {
            return Ok((None, tool));
        }
        // Its history is the intersection's, over the body and the box: every face and edge the body's own, kept,
        // and none of the box's (its own history describes the step that built it, not this one).
        return Ok((Some(half_space_wholly_on_kept_side(body)?), tool));
    }
    Ok((intersect(body, &tool)?, tool))
}

/// The part of `body` on one side of `plane`, with the box it is cut with, where
/// [`wholly_on_one_side`] takes the body to lie on one side and yet a whole side of its box is
/// past the plane by more than two faces can be apart and touch: on a body over about 10 m a
/// billionth of its size is more than that, and hides a slab the kernel can hold (#32093).
/// `None` where the box leaves no such slab, and where either half does not stand, so the body
/// counts as on one side as before. Both halves are made whichever is asked for, so that the two
/// always tell the same: a slab cut off the body, or none.
fn slab_cut(
    body: &Body,
    plane: &solidcore_record::Plane,
    positive: bool,
    half: impl Fn(bool) -> Result<Body>,
    intersect: &impl Fn(&Body, &Body) -> Result<Option<Body>>,
) -> Result<Option<(Body, Body)>> {
    if body.is_surface() {
        return Ok(None);
    }
    let contact = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("split: {e}")))?;
    if !body.exact_bounds()?.half_space_leaves_slab(crate::measure::corner_levels(body, plane)?, contact) {
        return Ok(None);
    }
    let part = |positive| -> Result<Option<(Body, Body)>> {
        let made = half(positive).and_then(|tool| Ok(intersect(body, &tool)?.map(|part| (part, tool))));
        match made {
            Ok(Some((part, tool))) => {
                if !crate::validation::would_keep("split", &part, &[body])? {
                    return Ok(None);
                }
                match part.measured_volume() {
                    Ok(volume) => Ok((volume > 0.0).then_some((part, tool))),
                    Err(e) if crate::smlib_boolean::stopped(&e) => Err(e),
                    Err(_) => Ok(None),
                }
            }
            Ok(None) => Ok(None),
            Err(e) if crate::smlib_boolean::stopped(&e) => Err(e),
            Err(_) => {
                // (its failure's words are not the next answer's)
                drop(solidcore_ops::session::take_failure_detail());
                Ok(None)
            }
        }
    };
    let Some(cut) = part(positive)? else { return Ok(None) };
    Ok(part(!positive)?.map(|_| cut))
}

/// The part of `body` inside the extruded section region. The prism is an auxiliary tool, so its
/// construction face roles are cleared before the intersection.
pub fn intersect_prism(
    body: &Body,
    plane: &solidcore_record::Plane,
    region: &solidcore_record::Region2,
    start: f64,
    end: f64,
) -> Result<Option<Body>> {
    let prism = || crate::build::extrude_whole_sides(plane, std::slice::from_ref(region), start, end, &|_, _| false);
    intersect_prism_with(body, prism, |body, tool| boolean(body, tool, BoolOp::Intersect))
}

/// [`intersect_prism`], the region's prism made by `prism` and the body's intersection with it by
/// `intersect` (the router's extrusion and boolean, for a body another kernel holds: that kernel
/// makes both).
pub fn intersect_prism_with(
    body: &Body,
    prism: impl FnOnce() -> Result<Vec<Body>>,
    intersect: impl FnOnce(&Body, &Body) -> Result<Option<Body>>,
) -> Result<Option<Body>> {
    let tool = prism()?.pop().ok_or_else(|| KernelError::Failed("section prism".into()))?.with_face_sources(None);
    intersect(body, &tool)
}

/// `body` cut by every one of `planes` at once, keeping what lies on the side each normal points away from (the
/// side [`half_space`] keeps with `positive` false): one boolean with their common region, made of boxes, where
/// cutting plane by plane would be one each. Planes its box lies wholly behind are passed over, and none left is no
/// boolean. Also the region cut with (`None` when no plane cut).
pub fn behind_planes(body: &Body, planes: &[solidcore_record::Plane]) -> Result<(Option<Body>, Option<Body>)> {
    behind_planes_with(body, planes, |body, region| boolean(body, region, BoolOp::Intersect))
}

/// [`behind_planes`], the body's intersection with the region made by `intersect` (the router's
/// boolean, for a body another kernel holds: that kernel makes it). The region's boxes are
/// solidcore's, intersected with each other by solidcore.
pub fn behind_planes_with(
    body: &Body,
    planes: &[solidcore_record::Plane],
    intersect: impl FnOnce(&Body, &Body) -> Result<Option<Body>>,
) -> Result<(Option<Body>, Option<Body>)> {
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
            Some(r) => boolean(&r, &side, BoolOp::Intersect)?.ok_or_else(|| KernelError::Failed("the planes keep nothing in common".into()))?,
        });
    }
    let Some(region) = region else { return Ok((Some(body.clone()), None)) };
    let region = region.with_face_sources(None);
    Ok((intersect(body, &region)?, Some(region)))
}

/// Whether `body`'s box lies wholly on the kept side of `plane` (`Some(true)`, the side its normal points to when
/// `positive`), wholly on the other (`Some(false)`), or across it (`None`). Within a billionth of the body's size of
/// the plane counts as on it: a body touching the plane is wholly on one side, as the boolean finds. On a large body
/// that can hide a slab the boolean would cut off, which [`slab_cut`] looks for.
fn wholly_on_one_side(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<Option<bool>> {
    let b = body.exact_bounds()?;
    let levels = crate::measure::box_levels(body, plane)?;
    Ok(b.half_space_side(levels, None).map(|above| above == positive))
}

/// Validated extrusion parameters for a half-space box so [`half_space_part`] rejects invalid
/// frames, out-of-range dimensions, and zero extents before skipping the sweep.
struct HalfBoxPlan {
    plane: solidcore_record::Plane,
    sq: solidcore_record::Region2,
    lo: f64,
    hi: f64,
}

#[cfg(test)]
std::thread_local! {
    static HALF_BOX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn half_box_builds_during<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = HALF_BOX_BUILDS.with(|c| {
        let v = c.get();
        c.set(0);
        v
    });
    let out = f();
    let count = HALF_BOX_BUILDS.with(|c| {
        let n = c.get();
        c.set(before);
        n
    });
    (out, count)
}

impl HalfBoxPlan {
    fn new(plane: solidcore_record::Plane, c: solidcore_record::Vec2, side: f64, reach: f64, positive: bool) -> Result<Self> {
        let sq = solidcore_record::Region2 {
            outer: solidcore_record::Loop2::polygon(&[
                solidcore_record::Vec2::new(c.x - side, c.y - side),
                solidcore_record::Vec2::new(c.x + side, c.y - side),
                solidcore_record::Vec2::new(c.x + side, c.y + side),
                solidcore_record::Vec2::new(c.x - side, c.y + side),
            ]),
            holes: vec![],
        };
        let (lo, hi) = if positive { (0.0, reach) } else { (-reach, 0.0) };
        crate::build::check_extrude_inputs(&plane, std::slice::from_ref(&sq), lo, hi)?;
        crate::build::region_ok(&sq)?;
        Ok(Self { plane, sq, lo, hi })
    }

    fn build(&self) -> Result<Body> {
        let _span = solidcraft_profile::span("kernel", "half_box");
        #[cfg(test)]
        HALF_BOX_BUILDS.with(|c| c.set(c.get() + 1));
        crate::build::extrude(&self.plane, std::slice::from_ref(&self.sq), self.lo, self.hi)?
            .pop()
            .ok_or_else(|| KernelError::Failed("half space".into()))
    }
}

fn half_box_plan(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<HalfBoxPlan> {
    // A body another kernel holds is checked without making its record: only its box is read
    // here (its kernel's), and the boolean that cuts it asks for what else it needs.
    if body.held_body().is_some() {
        body.require_brep_query("split")?;
    } else {
        body.require_brep("split")?;
    }
    let bb = body.exact_bounds()?;
    let reach = (bb.diagonal() + plane.origin.dist(bb.center())) * 2.0 + body.size();
    let c = plane.to_local(bb.center());
    HalfBoxPlan::new(*plane, c, reach, reach, positive)
}

/// A box covering everything of `body` on one side of a plane, its start cap in the plane.
pub(crate) fn half_box(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<Body> {
    half_box_plan(body, plane, positive)?.build()
}

/// A box covering everything of `body` on one side of a plane, its start cap in the plane, sized
/// from the body alone (see [`half_space_body_sized`]).
fn body_sized_half_box(body: &Body, plane: &solidcore_record::Plane, positive: bool) -> Result<Body> {
    body.require_brep("split")?;
    let bb = body.exact_bounds()?;
    // The same plane, its origin moved to the body's centre seen along the normal: the square
    // only has to cover the body around that point, and along the normal the box has to reach
    // past the body's farthest point. Neither depends on where the plane's origin sits, in the
    // plane or not, so a body or a plane origin far from the world origin is not refused for that.
    let frame = solidcore_record::Plane { origin: plane.to_world(plane.to_local(bb.center())), ..*plane };
    let side = bb.diagonal() * 2.0;
    let reach = (bb.diagonal() + plane.height(bb.center()).abs()) * 2.0;
    if ![side, reach].iter().all(|&x| crate::build::build_parameter_in_range(x)) {
        return Err(KernelError::HalfSpaceOutOfRange);
    }
    HalfBoxPlan::new(frame, solidcore_record::Vec2::new(0.0, 0.0), side, reach, positive)?.build()
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod placement_tests;
