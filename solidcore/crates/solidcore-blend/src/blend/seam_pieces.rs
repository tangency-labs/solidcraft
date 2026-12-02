//! (not upstream) A blend's chain taken off the seam of a closed face (a closed B-spline face,
//! a cone or cylinder, a torus) where the seam's vertex cuts off a piece of the chain shorter
//! than the blend reaches.
//!
//! Upstream: none (SolidCraft #19691; cones and tori #23648, #19689). A seam is the surface's parameterisation, not a feature
//! of the body (#2864). The session blends a chain across a seam's vertex with two solvers
//! joined there. Where the seam cuts a piece off the chain shorter than the blend's sizes (a
//! notch cut 0.0001 mm past the seam of an extruded spline outline leaves a 0.0001 mm piece of
//! the rim between the seam and the notch), the piece's blend cannot hold a corner: the corner
//! at the piece's other end mitres the next blend against the blend past the seam, which the
//! piece's solver does not reach, and its rails run on past both its ends. The rim is one curve
//! there, which only the seam splits. A cone's rim notched 2.788e-5 rad past its seam leaves a
//! piece whose rails are within the part's resolution at every size (#23648); a half torus's
//! flat rim notched 9.75e-5 mm past its seam puts the corner at the notch past the seam, on the
//! next piece's rail (#19689).
//!
//! | Rust                            | What                                                   |
//! |---------------------------------|--------------------------------------------------------|
//! | [`chain_off_short_seam_pieces`] | each such face's seam moved into the widest gap the chain leaves on it, the pieces joined |
//! | [`short_seam_piece_faces`]      | the faces it would turn, `b` not edited (for a caller that turns on a copy) |
//!
//! **The face and its seam.** The seam's face is closed in u. Its seam is moved into the middle
//! of the widest gap the chain's edges on it leave in u, by [`turn_seam`]: the face keeps its
//! point set, its id and its attributes, and the pieces the old seam split are one edge again
//! ([`turn_seam`] joins them where they meet G1 between the same faces).
//! - A B-spline surface G1 across its seam (or an extrusion of a closed B-spline curve): the
//!   gap from the chain's trim curves' certified boxes, the surface split and joined the other
//!   way round there by [`spline_seam_at`].
//! - A cone or cylinder, or a torus: the surface turned about its own axis by
//!   [`seam_into_widest_gap`], given the chain's arcs on the face as its boundary (each arc
//!   there and back, so the window is the arcs' own, found exactly from their extrema). A
//!   closed edge of the chain on the face (a whole circle) is left out: any seam crosses it,
//!   and it keeps one vertex wherever the seam is. A torus is turned only about its axis.
//!
//! The Roll-over's second pass does the same for its cylinders
//! ([`crate::blend::blend_corner::rollover::chain_off_seams`], #19505). The seam is not put back
//! after the blend: put back, it would split the blend's rail on the face at the old seam's
//! line, as close to the corner as the piece was.
//!
//! **A seam made an edge.** A face on a closed surface can come out of a boolean as two faces on
//! that one surface, split along the surface's seam (a half-sphere cap joined onto a tube and
//! the tube onto a block: the cap's seam meridian runs from the block to the tube's rim, and the
//! cap is two faces on either side of it). The edge between them runs on the seam, so the merge
//! that takes out edges between two faces of one surface leaves it, and it splits the chain as
//! a seam does, with a Join between the two faces at its vertex. Where it cuts off a piece of
//! the chain no longer than the blend reaches, the two faces are given their surface turned so
//! that its seam lies in the middle of the widest gap the chain's arcs on them leave, and joined
//! across the edge into one face ([`join_on_copy`], the shell's join of such a split); the
//! chain's two pieces at the edge's vertex are then one edge. A cone or a sphere; a split that
//! does not join (the two faces not one surface after all) is left as it was (#20980: a round
//! on the rim of a capped tube where the rim crosses a sharp crease, 0.56 from the seam's edge).
//!
//! **Which pieces.** A chain edge that ends at a seam's vertex where the chain runs on into its
//! next piece across the seam ([`side_edgeuse_across_seam_vertex`]: the only other edge there
//! is the seam, the two pieces G1 between the same two faces) or across a seam made an edge (the
//! only other edge there lies between the two pieces' other faces, two faces of one cone or
//! sphere, the two pieces G1 sharing their first face), the two asked at one reach and
//! one of them proved no longer than it ([`Curve::proved_length_at_most`]). A chain whose
//! pieces at a seam are all longer, or asked at different sizes (joined, they are one edge,
//! which takes one size), is blended as before: the Join at the seam holds.
//!
//! **A seam made an edge beside the chain.** Such an edge can also run beside the chain rather
//! than across it: a tube that is two faces of one cylinder, split along a generator 0.224 from
//! the rim the round runs along, leaves the face the round rolls on a strip narrower than the
//! round reaches, and the side edge at the rim's end (the tube's circle onto its cap) is cut
//! 0.224 from the rim by the split's vertex, so the round's rail runs on past the side edge it
//! must end on (#20980). At each vertex where the chain runs on from one of its edges into
//! another (a corner of the chain; at an end of the chain the round ends on, or rolls over, the
//! faces past it, #17345), a side edge that is not of the chain and
//! is proved no longer than the blend reaches there, whose other end is a vertex of an edge
//! between two faces of one cone or sphere, one of them a face of both the chain edge and the
//! side edge, the face the blend rolls on ([`splits_beside`]): that split is joined as above.
//!
//! Deviations: not a port. No recursion.
//!
//! [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
//! [`spline_seam_at`]: crate::surface::spline_seam::spline_seam_at
//! [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap

use crate::blend::blend_corner::end::side_edgeuse_across_seam_vertex;
use crate::blend::chain_seams::{analytic_seam_in_gap, spline_seam_in_gap};
use crate::blend::fillet_corner::p1::test_g1_continuity;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::turn_seam;
use crate::topology::brep::seam_turn::{join_on_copy, SeamSplit};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The most halvings a piece's certified length takes ([`Curve::proved_length_at_most`]).
///
/// [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
const LENGTH_PIECES: usize = 256;

/// The chain `edges` of a blend taken off the seams of closed faces where a seam's vertex cuts
/// off a piece of the chain no longer than the blend reaches there (module docs), in `b`.
/// `reach` is how far the blend of each edge reaches (its largest size; a round's radius): one
/// for every edge, or one an edge. `Some` where a seam was moved, with each edge
/// of the chain as it is on `b` now, and its place in `edges`: an edge the turn left, or the
/// edge that took its place, between the same two faces and through its middle (a closed edge
/// of the chain on the face, a whole circle, split at the new seam and joined again at the old
/// seam's vertex, may be another edge now). Of two pieces joined, one edge runs over both and
/// is given once, at the place of the piece that is left. A seam made an edge is taken out by
/// joining its two faces (module docs); the face that is left stands for both there. `None`,
/// and `b` untouched, where no seam was moved.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` that is not finite or not positive, or that is
/// neither one nor one an edge; those of the topology walks, the seam and tangency tests, the
/// length enclosure, [`seam_into_widest_gap`] and [`turn_seam`]; a cancellation, or an
/// unported step, of a join. After an error `b` may have a seam moved: the caller works on a
/// copy.
///
/// [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap
pub fn chain_off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<Option<Vec<(usize, EdgeId)>>> {
    let (faces, splits) = short_pieces(k, b, edges, reach)?;
    if faces.is_empty() && splits.is_empty() {
        return Ok(None);
    }
    // each chain edge's faces and its middle, for the edge that takes its place
    let mut marks = Vec::new();
    for &e in edges {
        let mut on = edge::faces(b, e, None)?;
        on.sort();
        marks.push((on, middle(k, b, e)?));
    }
    let mut moved = false;
    // each face a join took out, and the face it joined
    let mut joined: Vec<(FaceId, FaceId)> = Vec::new();
    for split in splits {
        if b.edge(split.edge).is_err() || split.faces.iter().any(|&f| b.face(f).is_err()) {
            continue;
        }
        let joined_cause = join_on_copy(k, b, &split)?;
        if joined_cause.is_some() {
            // not one surface after all: left as it was
            continue;
        }
        moved = true;
        let [f, g] = split.faces;
        match (b.face(f).is_ok(), b.face(g).is_ok()) {
            (true, false) => joined.push((g, f)),
            (false, true) => joined.push((f, g)),
            _ => {}
        }
    }
    let live: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|&e| b.edge(e).is_ok())
        .collect();
    for f in faces {
        if b.face(f).is_err() {
            continue;
        }
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        let turned = if matches!(
            surface.kind(),
            SurfaceKind::Cone(_) | SurfaceKind::Torus(_) | SurfaceKind::Sphere(_)
        ) {
            turned_about_axis(k, b, f, &live)?
        } else {
            spline_seam_in_gap(k, b, f, &live)?
        };
        let Some(turned) = turned else {
            continue;
        };
        turn_seam(k, b, f, turned)?;
        moved = true;
    }
    if !moved {
        return Ok(None);
    }
    let now = b.edge_list().to_vec();
    let mut left: Vec<(usize, EdgeId)> = Vec::new();
    let mut gone = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        if now.contains(&e) {
            left.push((i, e));
        } else {
            gone.push(i);
        }
    }
    for i in gone {
        let Some((on, Some(at))) = marks.get(i) else {
            continue;
        };
        // a face a join took out is the face it joined now
        let mut on: Vec<FaceId> = on
            .iter()
            .map(|&f| {
                joined
                    .iter()
                    .find(|&&(gone, _)| gone == f)
                    .map_or(f, |&(_, kept)| kept)
            })
            .collect();
        on.sort();
        for &x in &now {
            if left.iter().any(|&(_, y)| y == x) {
                continue;
            }
            let mut faces = edge::faces(b, x, None)?;
            faces.sort();
            if faces != on {
                continue;
            }
            let near = b.tolerance().max(b.edge(x)?.tolerance);
            if crate::query::edge::closest_point(k, b, x, *at)?.is_some_and(|c| c.distance <= near)
            {
                left.push((i, x));
                break;
            }
        }
    }
    left.sort_by_key(|&(i, _)| i);
    Ok(Some(left))
}

/// The point of edge `e` at the middle of its interval; `None` for an edge without curve.
fn middle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let t = interval.min() + (interval.max() - interval.min()) / 2.0;
    Ok(Some(curve.evaluate_point(k, t)?))
}

/// The faces of `b` whose seam [`chain_off_short_seam_pieces`] would move off the chain
/// `edges` (`reach` as it takes it): each seam's face at a vertex where the seam cuts off a
/// piece of the chain no longer than the blend reaches, whatever its surface, and the two faces
/// of each seam made an edge that does (module docs). Empty where there is none; `b` is not
/// edited.
///
/// # Errors
/// As [`chain_off_short_seam_pieces`], but for the turns and joins.
pub fn short_seam_piece_faces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<Vec<FaceId>> {
    let (mut faces, splits) = short_pieces(k, b, edges, reach)?;
    for split in splits {
        for f in split.faces {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

/// The seams' faces of [`short_seam_piece_faces`], and the seams made an edge, each as the
/// split its two faces are joined across.
///
/// # Errors
/// As [`short_seam_piece_faces`].
fn short_pieces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<(Vec<FaceId>, Vec<SeamSplit>)> {
    if !(reach.len() == 1 || reach.len() == edges.len()) {
        return Err(SolidError::invalid_input(
            OP,
            "reach neither one nor one an edge",
        ));
    }
    if !reach.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "reach not finite and positive",
        ));
    }
    let reach_of = |i: usize| reach.get(if reach.len() == 1 { 0 } else { i }).copied();
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut faces: Vec<FaceId> = Vec::new();
    let mut splits: Vec<SeamSplit> = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        let Some(&eu) = edge::edgeuses(b, e, None, None)?.first() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        for at in [start, end].into_iter().flatten() {
            if let Some(reach) = reach_of(i) {
                for (x, pair) in splits_beside(k, b, e, at, edges, reach)? {
                    if !splits.iter().any(|s| s.edge == x) {
                        if let Some(split) = split_off_chain(k, b, x, pair, edges)? {
                            splits.push(split);
                        }
                    }
                }
            }
            let (n, made) = match side_edgeuse_across_seam_vertex(k, b, eu, at, tol_deg)? {
                Some(next) => (eu1::edge(b, next)?, None),
                None => match split_across(k, b, e, at, tol_deg)? {
                    Some((n, x, pair)) => (Some(n), Some((x, pair))),
                    None => continue,
                },
            };
            let Some(n) = n else {
                continue;
            };
            // two pieces joined are one edge, which takes one size
            let Some(reach) = edges
                .iter()
                .position(|&x| x == n)
                .and_then(reach_of)
                .filter(|r| reach_of(i).is_some_and(|q| q.to_bits() == r.to_bits()))
            else {
                continue;
            };
            if !(no_longer_than(k, b, e, reach)? || no_longer_than(k, b, n, reach)?) {
                continue;
            }
            if let Some((x, pair)) = made {
                if !splits.iter().any(|s| s.edge == x) {
                    if let Some(split) = split_off_chain(k, b, x, pair, edges)? {
                        splits.push(split);
                    }
                }
                continue;
            }
            for x in vertex::edges(b, at, None)? {
                if x == e || x == n {
                    continue;
                }
                let on = edge::faces(b, x, None)?;
                if let [f] = on.as_slice() {
                    if !faces.contains(f) && edge::is_seam(k, b, x)? {
                        faces.push(*f);
                    }
                }
            }
        }
    }
    Ok((faces, splits))
}

/// Chain edge `e` continued across its end `at` over a seam made an edge (module docs): `at`
/// joins `e`, between faces F and G, and two other edges, N between F and H and X between G
/// and H, with G and H two faces of one cone or sphere ([`one_closed_surface`]), and `e` and
/// N G1 at `at` (within `tol_deg`). `(N, X, [G, H])`; `None` for anything else, and for a closed
/// `e` or N.
///
/// # Errors
/// Those of the topology walks, the surfaces' reads and the tangency test.
fn split_across(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    tol_deg: f64,
) -> Result<Option<(EdgeId, EdgeId, [FaceId; 2])>> {
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let others: Vec<EdgeId> = vertex::edges(b, at, None)?
        .into_iter()
        .filter(|&x| x != e)
        .collect();
    let on_e = edge::faces(b, e, None)?;
    let (&[p, q], &[f0, f1]) = (others.as_slice(), on_e.as_slice()) else {
        return Ok(None);
    };
    for (n, x) in [(p, q), (q, p)] {
        if n == x || edge::is_closed(b, n)? {
            continue;
        }
        let on_n = edge::faces(b, n, None)?;
        let &[g0, g1] = on_n.as_slice() else {
            continue;
        };
        // the face e and N share, and their other faces G and H
        let (g, h) = if g0 == f0 || g1 == f0 {
            (f1, if g0 == f0 { g1 } else { g0 })
        } else if g0 == f1 || g1 == f1 {
            (f0, if g0 == f1 { g1 } else { g0 })
        } else {
            continue;
        };
        if g == h || g == g0 || g == g1 {
            continue;
        }
        let mut across = edge::faces(b, x, None)?;
        across.sort();
        let mut pair = [g, h];
        pair.sort();
        if across.as_slice() != pair.as_slice()
            || !one_closed_surface(b, g, h)?
            || !runs_on_seam(k, b, x, g)?
        {
            continue;
        }
        if test_g1_continuity(k, b, Some(at), Some(e), Some(n), tol_deg)?.0 {
            return Ok(Some((n, x, [g, h])));
        }
    }
    Ok(None)
}

/// The seams made an edge beside chain edge `e` at its end `at` (module docs), where the chain
/// `edges` runs on through `at` into another of its edges: for each other edge S at `at` that is
/// not of the chain and is proved no longer than `reach`, each
/// edge X at S's other end between two faces G and H of one cone or sphere
/// ([`one_closed_surface`]), one of them a face of `e` and of S: the face the blend rolls on,
/// which X narrows to a strip. `(X, [G, H])` each; empty for a closed S.
///
/// # Errors
/// Those of the topology walks, the surfaces' reads and the length enclosure.
fn splits_beside(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<Vec<(EdgeId, [FaceId; 2])>> {
    let on_e = edge::faces(b, e, None)?;
    let mut found = Vec::new();
    let through = vertex::edges(b, at, None)?;
    // a corner of the chain: it runs on through `at` into another of its edges (an end of the
    // chain, where the round ends on or rolls over the faces past it, is left to those)
    if !through.iter().any(|&x| x != e && edges.contains(&x)) {
        return Ok(found);
    }
    for side in through {
        if edges.contains(&side) || edge::is_closed(b, side)? {
            continue;
        }
        let (Some(s), Some(z)) = edge::start_end_vertices(b, side)? else {
            continue;
        };
        let far = if s == at { z } else { s };
        let on_side = edge::faces(b, side, None)?;
        let mut beside = Vec::new();
        for x in vertex::edges(b, far, None)? {
            if x == side || edges.contains(&x) {
                continue;
            }
            let mut pair = edge::faces(b, x, None)?;
            pair.sort();
            let &[g, h] = pair.as_slice() else {
                continue;
            };
            // the face the blend rolls on, which the split narrows: a face of `e`, of S and of X
            let narrows = [g, h]
                .iter()
                .any(|f| on_e.contains(f) && on_side.contains(f));
            if g != h && narrows && one_closed_surface(b, g, h)? && runs_on_seam(k, b, x, g)? {
                beside.push((x, [g, h]));
            }
        }
        if !beside.is_empty() && no_longer_than(k, b, side, reach)? {
            found.extend(beside);
        }
    }
    Ok(found)
}

/// Whether edge `x` runs on the seam of face `g`'s surface (a cone, a sphere or a torus, whose
/// STEP u is the sweep angle and whose seam is u = 0): its middle lies within its tolerance of
/// the seam's point at the same v. An edge the boolean left on the seam between two faces of
/// one surface is such; a split a user made across or along the surface elsewhere is not, and
/// is kept. `false` for an edge without curve or a face without surface.
///
/// # Errors
/// Those of the edge's evaluation and of the surface's inversion and evaluation.
fn runs_on_seam(k: &Kernel, b: &Brep, x: EdgeId, g: FaceId) -> Result<bool> {
    let (Some(at), Some(surface)) = (middle(k, b, x)?, b.face(g)?.surface.as_ref()) else {
        return Ok(false);
    };
    let tol = b.edge(x)?.tolerance.max(k.tolerances.zone_tol_3d);
    let uv = match surface.step_inversion_unbounded(k, at, tol) {
        Ok((uv, _)) => uv,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        // off the surface: not its seam
        Err(_) => return Ok(false),
    };
    let seam = surface.evaluate_step_point(k, Point2::new(0.0, uv.y))?;
    Ok(seam.distance(at) <= tol)
}

/// Whether faces `g` and `h` lie on one cone or one sphere: the same kind, a cone the other's
/// within the cones' tolerance (`Cone::approx_eq`, as the shell's seam splits take it), a
/// sphere of the other's centre and radius within the body's tolerance (its B-spline net
/// is the face's own, so not compared) and the same way out.
///
/// # Errors
/// Those of reading the faces.
fn one_closed_surface(b: &Brep, g: FaceId, h: FaceId) -> Result<bool> {
    let (Some(sg), Some(sh)) = (b.face(g)?.surface.as_ref(), b.face(h)?.surface.as_ref()) else {
        return Ok(false);
    };
    Ok(match (sg.kind(), sh.kind()) {
        (SurfaceKind::Cone(a), SurfaceKind::Cone(z)) => a.approx_eq(z),
        (SurfaceKind::Sphere(a), SurfaceKind::Sphere(z)) => {
            let within = b.tolerance();
            (a.base.position().origin() - z.base.position().origin()).length() <= within
                && (a.radius - z.radius).abs() <= within
                && a.inside_out() == z.inside_out()
        }
        _ => false,
    })
}

/// The seam made the edge `x` between the faces `pair` (one cone or sphere) as the split
/// [`join_on_copy`] joins: both faces given their surface turned so that its seam lies in the
/// middle of the widest gap the arcs of the chain `edges` on either face leave about its axis
/// ([`analytic_seam_in_gap`]). `None` where `x` is closed or the arcs leave no gap.
///
/// # Errors
/// Those of the topology walks and of [`analytic_seam_in_gap`].
fn split_off_chain(
    k: &Kernel,
    b: &Brep,
    x: EdgeId,
    pair: [FaceId; 2],
    edges: &[EdgeId],
) -> Result<Option<SeamSplit>> {
    let (Some(s), Some(z)) = edge::start_end_vertices(b, x)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    let [g, _] = pair;
    let Some(was) = b.face(g)?.surface.clone() else {
        return Ok(None);
    };
    let mut arcs = Vec::new();
    for &e in edges {
        let on = edge::faces(b, e, None)?;
        if pair.iter().any(|f| on.contains(f)) && !edge::is_closed(b, e)? {
            arcs.push(e);
        }
    }
    if arcs.is_empty() {
        return Ok(None);
    }
    let Some((turned, _)) = analytic_seam_in_gap(k, b, g, &arcs, b.tolerance())? else {
        return Ok(None);
    };
    Ok(Some(SeamSplit {
        edge: x,
        faces: pair,
        ends: [s, z],
        was,
        turned,
    }))
}

const OP: &str = "blend::seam_pieces::chain_off_short_seam_pieces";

/// Whether edge `e` is proved no longer than `limit`; a curve whose length has no enclosure is
/// not.
fn no_longer_than(k: &Kernel, b: &Brep, e: EdgeId, limit: f64) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    match curve.proved_length_at_most(k, &b.edge(e)?.interval, limit, LENGTH_PIECES) {
        Ok(at_most) => Ok(at_most == Some(true)),
        Err(SolidError::Unsupported { .. }) => Ok(false),
        Err(x) => Err(x),
    }
}

/// The surface of face `f`, a cone or a torus, turned about its axis so that its seam is in the
/// middle of the widest gap the chain's arcs on `f` leave about the axis ([`analytic_seam_in_gap`],
/// the arcs as its boundary, each there and back; closed edges left out). `None` where the chain
/// has no arc on `f` that is not closed, or its arcs leave no gap.
fn turned_about_axis(k: &Kernel, b: &Brep, f: FaceId, edges: &[EdgeId]) -> Result<Option<Surface>> {
    let mut arcs = Vec::new();
    for &e in edges {
        if edge::faces(b, e, None)?.contains(&f) && !edge::is_closed(b, e)? {
            arcs.push(e);
        }
    }
    if arcs.is_empty() {
        return Ok(None);
    }
    Ok(analytic_seam_in_gap(k, b, f, &arcs, b.tolerance())?.map(|(turned, _)| turned))
}
