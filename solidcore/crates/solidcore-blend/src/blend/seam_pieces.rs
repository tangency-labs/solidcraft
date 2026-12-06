//! (not upstream) A blend's chain taken off the seam of a closed face (a closed B-spline face,
//! a cone or cylinder, a torus) where the seam's vertex cuts off a piece of the chain shorter
//! than the blend reaches, or where the seam touches the chain at a vertex.
//!
//! Upstream: none (SolidCraft #19691; cones and tori #23648, #19689; a seam between two faces
//! #23833). A seam is the surface's parameterisation, not a feature
//! of the body (#2864). The session blends a chain across a seam's vertex with two solvers
//! joined there. Where the seam cuts a piece off the chain shorter than the blend's sizes (a
//! notch cut 0.0001 mm past the seam of an extruded spline outline leaves a 0.0001 mm piece of
//! the rim between the seam and the notch), the piece's blend cannot hold a corner: the corner
//! at the piece's other end mitres the next blend against the blend past the seam, which the
//! piece's solver does not reach, and its rails run on past both its ends. The rim is one curve
//! there, which only the seam splits. A cone's rim notched 2.788e-5 rad past its seam leaves a
//! piece whose rails are within the part's resolution at every size (#23648); a half torus's
//! flat rim notched 9.75e-5 mm past its seam puts the corner at the notch past the seam, on the
//! next piece's rail (#19689). A boss's cylinder whose seam lies 6.68 degrees short of a pocket's
//! side wall leaves a 0.70 mm piece of the pocket floor's edge along it, under a round of 1.5
//! (#23833). A radial hole whose wall passes within the tolerance of a cylinder's seam has its
//! opening touch the seam: a vertex on the seam splits the opening in two and the seam in two
//! there, and the Join of the two pieces' blends at it has the seam's two edges between them on
//! the cylinder, which no size changes (solidcore#3474).
//!
//! | Rust                            | What                                                   |
//! |---------------------------------|--------------------------------------------------------|
//! | [`chain_off_short_seam_pieces`] | each such face's seam moved into the widest gap the chain leaves on it, the pieces joined |
//! | [`short_seam_piece_faces`]      | the faces it would turn or join, `b` not edited (for a caller that turns on a copy) |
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
//! **A seam between two faces.** A face that crosses its surface's seam is split there, into
//! two faces on the one surface (the boss's side face of #23833: its seam's ruling is an edge
//! between the two, and the seam cuts the floor edge along the boss into two). There the two
//! faces are given their surface turned about its axis into the middle of the widest gap they
//! leave round it and joined across the split ([`join_across_seam`]), as the shell joins them
//! before its offset ([`seam_split`], a cone or cylinder): the face is one again, and the
//! pieces of each edge the seam split are one edge again. A sphere's split is read the same way
//! ([`sphere_seam_split`]): a half sphere's cap left as two faces split along its seam meridian
//! from its rim to its pole (solidcraft#20980).
//!
//! **A seam between two faces beside the chain.** Such a split can also run beside the chain:
//! a tube that is two faces of one cylinder, split along a generator 0.224 from the rim the
//! round runs along, leaves the face the round rolls on a strip narrower than the round reaches,
//! and the side edge at the rim's end (the tube's circle onto its cap) cut 0.224 long by the
//! split's vertex, so the round's rail runs on past the side edge it must end on
//! (solidcraft#20980). At each vertex where the chain runs on from one of its edges into another
//! (a corner of the chain; at an end of the chain the round ends on, or rolls over, the faces
//! past it, solidcraft#17345), a side edge not of the chain, proved no longer than the blend
//! reaches there, that ends on a seam split of the face the blend rolls on, is joined as above
//! ([`splits_beside`]). At an end of the chain the same is done only where the split runs up to
//! the chain: a cylinder cut by a slanted flat whose seam ruling passes 3.04 from the flat's
//! lower corner is split there from its bottom rim up to the flat's edge, 6.86 along the edge.
//! The wedge between the edge, the rim and the split is 3.04 wide at the rim, and a round of
//! the edge whose contact line on the cylinder passes the split's foot (from radius 4.903) has
//! no edge of the wedge to end on (solidcraft#26811).
//!
//! **A piece that is not picked.** Where a picked edge ends at a seam split's vertex and its
//! curve runs on into a piece that is not picked ([`across_seam_split`]), the split is joined
//! whatever the pieces' length: the two are one edge that the seam alone splits, no blend ends
//! in the middle of a smooth edge, and the session runs a picked edge on across a seam's own
//! vertex in the same way (`runs_on_across_seams`, #2864). The picked edge is then the whole
//! edge (solidcraft#26811).
//!
//! The Roll-over's second pass does the same for its cylinders
//! ([`crate::blend::blend_corner::rollover::chain_off_seams`], #19505). The seam is not put back
//! after the blend: put back, it would split the blend's rail on the face at the old seam's
//! line, as close to the corner as the piece was.
//!
//! **Which pieces.** A chain edge that ends at a seam's vertex where the chain runs on into its
//! next piece across the seam ([`side_edgeuse_across_seam_vertex`]: the only other edge there
//! is the seam, the two pieces G1 between the same two faces; or [`across_seam_split`]: the
//! only other edge there is a seam split's, the two pieces G1 between one face and the
//! split's two), the two asked at one reach and
//! one of them proved no longer than it ([`Curve::proved_length_at_most`]). A chain whose
//! pieces at a seam are all longer, or asked at different sizes (joined, they are one edge,
//! which takes one size), or chamfered along different sides (one along the seam's face, the
//! other along the face across: one edge runs along one face), is blended as before: the Join
//! at the seam holds. A face's seam is turned whole, and [`turn_seam`] joins the pieces at every
//! vertex the seam ended at: a face with such a pair at any of its seam's vertices, or a touch
//! whose next piece the blend does not cover (below), is not turned.
//!
//! **A seam that touches the chain.** Where the seam of a cone or cylinder runs on through the
//! chain's vertex instead of ending at it ([`seam_touch`]: the vertex's other edges are the
//! next piece, G1 between the same two faces, and two seam edges of the cone's face, which lies
//! on both sides of the seam there), the chain does not cross the seam: the seam's face lies
//! between the two pieces on both sides of the seam, and the Join there has the seam's edges
//! between its blends at every size. Those pieces are taken off the seam whatever their length,
//! asked at one size and along one side as above. The next piece need not be picked where the
//! session runs a picked edge on into it across another seam's vertex (`runs_on_across_seams`,
//! #2864, here within the kernel's angular tolerance): it is then blended at that edge's size
//! along its side, so a hole's opening picked by one piece, the other piece reached across the
//! hole's own seam, is blended whole. A cone or cylinder has one seam line, so the two seam
//! edges at the vertex are one seam; a torus's or a closed B-spline's u and v seams meeting
//! there are not read as a touch.
//!
//! Deviations: not a port. No recursion.
//!
//! [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
//! [`spline_seam_at`]: crate::surface::spline_seam::spline_seam_at
//! [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap

use crate::blend::blend_corner::end::side_edgeuse_across_seam_vertex;
use crate::blend::chain_seams::{analytic_seam_in_gap, spline_seam_in_gap};
use crate::blend::fillet_executive::p2::RunOn;
use crate::blend::fillet_executive::session::runs_on_across_seams;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{
    join_across_seam, seam_split, sphere_seam_split, turn_seam, SeamSplit,
};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The most halvings a piece's certified length takes ([`Curve::proved_length_at_most`]).
///
/// [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
const LENGTH_PIECES: usize = 256;

/// The chain `edges` of a blend taken off the seams of closed faces where a seam's vertex cuts
/// off a piece of the chain no longer than the blend reaches there, or where a seam touches the
/// chain at a vertex (module docs), in `b`.
/// `reach` is how far the blend of each edge reaches (its largest size; a round's radius): one
/// for every edge, or one an edge. `along` is, for a chamfer, the face each edge's first
/// distance runs along, one an edge (a face of the edge); empty for a blend without sides.
/// `Some` where a seam was moved, with each edge
/// of the chain as it is on `b` now, and its place in `edges`: an edge the turn left, or the
/// edge that took its place, between the same two faces and through its middle (a closed edge
/// of the chain on the face, a whole circle, split at the new seam and joined again at the old
/// seam's vertex, may be another edge now). Of two pieces joined, one edge runs over both and
/// is given once, at the place of the piece that is left; an edge on a face a seam split's
/// join took out is matched on the joined face. `None`, and `b` untouched, where no seam was
/// moved. A seam split ([`seam_split`]) is read again on `b` as the joins before it left it and
/// joined on a copy of `b`, which replaces `b` where the join builds; one that no longer reads
/// or does not join is left as it is (a seam is only the surface's parameterisation: its
/// pieces are blended across it as before).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` that is not finite or not positive, or that is
/// neither one nor one an edge, or an `along` neither empty nor one an edge; those of the
/// topology walks, the seam and tangency tests, the length enclosure, [`seam_into_widest_gap`]
/// and [`turn_seam`]; a cancellation; those of copying `b` for a join. After an error `b` may
/// have a seam moved: the caller works on a copy.
///
/// [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap
pub fn chain_off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
    along: &[FaceId],
) -> Result<Option<Vec<(usize, EdgeId)>>> {
    let Pieces {
        faces,
        splits,
        run_on,
    } = pieces(k, b, edges, reach, along)?;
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
    // each face a join took out, and the face it is part of now
    let mut joined: Vec<(FaceId, FaceId)> = Vec::new();
    for found in splits {
        k.check_cancelled(OP)?;
        // read again on `b` as the joins before left it: an edge or a face may be gone, the gap
        // round the axis narrower
        if b.edge(found.edge).is_err() {
            continue;
        }
        let split = match split_of(k, b, found.edge) {
            Ok(Some(split)) => split,
            Err(c) if c.is_cancelled() => return Err(c),
            Ok(None) | Err(_) => continue,
        };
        let mut trial = b.clone_standing_for_self_keeping_definitions()?;
        let into = match join_across_seam(
            k,
            &mut trial,
            split.edge,
            split.faces,
            split.ends,
            &split.turned,
        ) {
            Ok(into) => into,
            Err(c) if c.is_cancelled() => return Err(c),
            Err(_) => continue,
        };
        *b = trial;
        for f in split.faces {
            if f != into {
                joined.push((f, into));
            }
        }
        moved = true;
    }
    // the chain as the joins left it: a piece a join took out is the edge that runs over it now
    let mut live: Vec<EdgeId> = if moved {
        on_b_now(k, b, edges, &marks, &joined)?
            .into_iter()
            .map(|(_, e)| e)
            .collect()
    } else {
        edges.to_vec()
    };
    // and the pieces past a touching seam the session runs the chain on into: the blend covers
    // them too, so the gap is the one they leave with it
    for n in run_on {
        if b.edge(n).is_ok() && !live.contains(&n) {
            live.push(n);
        }
    }
    for f in faces {
        let f = joined_into(&joined, f);
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        let turned = if matches!(surface.kind(), SurfaceKind::Cone(_) | SurfaceKind::Torus(_)) {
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
    Ok(Some(on_b_now(k, b, edges, &marks, &joined)?))
}

/// Each chain edge of `edges` as it is on `b` now, with its place in `edges` (as
/// [`chain_off_short_seam_pieces`] returns them): an edge still on `b`, or the edge between its
/// faces `marks` (followed through the joins `joined`) through its middle; one taken out by a
/// join that another chain edge's place already holds is left out.
///
/// # Errors
/// Those of the topology walks and the closest point.
fn on_b_now(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    marks: &[(Vec<FaceId>, Option<Point3>)],
    joined: &[(FaceId, FaceId)],
) -> Result<Vec<(usize, EdgeId)>> {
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
        let mut on: Vec<FaceId> = on.iter().map(|&f| joined_into(joined, f)).collect();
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
    Ok(left)
}

/// The face that face `f` is part of after the joins `joined` (each face a join took out and
/// the face it joined), followed through later joins; `f` itself where none took it out.
fn joined_into(joined: &[(FaceId, FaceId)], f: FaceId) -> FaceId {
    let mut at = f;
    // each join takes out one face, so the chain is at most as long as the list
    for _ in 0..joined.len() {
        match joined.iter().find(|&&(g, _)| g == at) {
            Some(&(_, into)) => at = into,
            None => break,
        }
    }
    at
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
/// piece of the chain no longer than the blend reaches (whatever its surface) or touches the
/// chain (a cone's or cylinder's), and the two faces of each seam split there it would join.
/// Empty where there is none; `b` is not edited.
///
/// # Errors
/// As [`chain_off_short_seam_pieces`], but for the turns.
pub fn short_seam_piece_faces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<Vec<FaceId>> {
    let Pieces {
        mut faces, splits, ..
    } = pieces(k, b, edges, reach, &[])?;
    for split in splits {
        faces.extend(split.faces);
    }
    Ok(faces)
}

/// The seams a chain is taken off ([`pieces`]).
#[derive(Default)]
struct Pieces {
    /// Each face whose seam edge (both its sides on the face) cuts off a short piece, or whose
    /// seam touches the chain ([`seam_touch`]).
    faces: Vec<FaceId>,
    /// Each seam split ([`seam_split`]) whose edge cuts off a short piece.
    splits: Vec<SeamSplit>,
    /// Each next piece past a touching seam that is not picked, one the session runs a picked
    /// edge on into.
    run_on: Vec<EdgeId>,
}

/// The seams that cut off a piece of the chain `edges` no longer than `reach`, or touch it, as
/// [`chain_off_short_seam_pieces`] takes them (module docs, "Which pieces" and "A seam that
/// touches the chain"); `b` is not edited.
///
/// # Errors
/// As [`short_seam_piece_faces`].
fn pieces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
    along: &[FaceId],
) -> Result<Pieces> {
    if !(reach.len() == 1 || reach.len() == edges.len()) {
        return Err(SolidError::invalid_input(
            OP,
            "reach neither one nor one an edge",
        ));
    }
    if !(along.is_empty() || along.len() == edges.len()) {
        return Err(SolidError::invalid_input(
            OP,
            "along neither empty nor one an edge",
        ));
    }
    if !reach.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "reach not finite and positive",
        ));
    }
    let reach_of = |i: usize| reach.get(if reach.len() == 1 { 0 } else { i }).copied();
    // every edge's size: the name reach is one edge's size further down
    let reaches = reach;
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut out = Pieces::default();
    // the pieces the session runs a picked edge on into across seams' vertices (#2864), each
    // blended at that edge's size along its side, as found within the kernel's angular
    // tolerance; read once, where a seam touches the chain
    let mut run_ons: Option<Vec<RunOn<EdgeId>>> = None;
    // the faces whose seam a turn must not join at one of its vertices: the pieces there asked
    // at different sizes or along different sides, or a touch's next piece neither picked nor
    // run on into
    let mut apart: Vec<FaceId> = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        let Some(&eu) = edge::edgeuses(b, e, None, None)?.first() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        for at in [start, end].into_iter().flatten() {
            if let Some(r) = reach_of(i) {
                for split in splits_beside(k, b, e, at, edges, r)? {
                    if one_size(b, &split, edges, reaches)?
                        && !out.splits.iter().any(|s| s.edge == split.edge)
                    {
                        out.splits.push(split);
                    }
                }
            }
            let (n, split, touch) = match side_edgeuse_across_seam_vertex(k, b, eu, at, tol_deg)? {
                Some(next) => match eu1::edge(b, next)? {
                    Some(n) => (n, None, None),
                    None => continue,
                },
                None => match across_seam_split(k, b, e, at, tol_deg)? {
                    Some((n, split)) => (n, Some(split), None),
                    None => match seam_touch(k, b, e, at, tol_deg)? {
                        Some((n, f)) => (n, None, Some(f)),
                        None => continue,
                    },
                },
            };
            // two pieces joined are one edge, which takes one size; past a seam that touches
            // the chain, the next piece may be one the session runs a picked edge on into, which
            // takes that edge's size and side
            let j = match edges.iter().position(|&x| x == n) {
                Some(j) => j,
                None if touch.is_some() => {
                    if run_ons.is_none() {
                        run_ons = Some(runs_on_across_seams(k, b, edges, tol_deg)?);
                    }
                    let Some(r) = run_ons.iter().flatten().find(|r| r.edge == n) else {
                        apart.extend(touch);
                        continue;
                    };
                    r.source
                }
                // a seam split's next piece that is not picked: the picked edge's curve runs
                // on into it, split there by the seam alone, and no blend ends in the middle
                // of a smooth edge. Joined, the picked edge is the whole edge
                None => {
                    if let Some(split) = split {
                        if one_size(b, &split, edges, reaches)?
                            && !out.splits.iter().any(|s| s.edge == split.edge)
                        {
                            out.splits.push(split);
                        }
                    }
                    continue;
                }
            };
            let Some(reach) =
                reach_of(j).filter(|r| reach_of(i).is_some_and(|q| q.to_bits() == r.to_bits()))
            else {
                if split.is_none() {
                    apart.extend(seam_faces_at(k, b, at, e, n)?);
                }
                continue;
            };
            // and runs along one face: the pieces' sides are the same face, or the split's two
            let one_side = match (along.get(i), along.get(j)) {
                (Some(p), Some(q)) => {
                    p == q
                        || split
                            .as_ref()
                            .is_some_and(|s| s.faces.contains(p) && s.faces.contains(q))
                }
                _ => true,
            };
            if !one_side {
                if split.is_none() {
                    apart.extend(seam_faces_at(k, b, at, e, n)?);
                }
                continue;
            }
            // a seam that touches the chain: the Join there holds at no size, whatever the
            // pieces' length
            if let Some(f) = touch {
                if !out.faces.contains(&f) {
                    out.faces.push(f);
                }
                if !edges.contains(&n) && !out.run_on.contains(&n) {
                    out.run_on.push(n);
                }
                continue;
            }
            if !(no_longer_than(k, b, e, reach)? || no_longer_than(k, b, n, reach)?) {
                continue;
            }
            if let Some(split) = split {
                if one_size(b, &split, edges, reaches)?
                    && !out.splits.iter().any(|s| s.edge == split.edge)
                {
                    out.splits.push(split);
                }
                continue;
            }
            for f in seam_faces_at(k, b, at, e, n)? {
                if !out.faces.contains(&f) {
                    out.faces.push(f);
                }
            }
        }
    }
    // a face's seam is turned whole: [`turn_seam`] joins the pieces at every vertex it ended
    // at, and the joined edge takes one size and one side
    out.faces.retain(|f| !apart.contains(f));
    Ok(out)
}

/// Whether the chain `edges` at each end of seam split `split` are asked at one size (`reach`:
/// one for all, or one an edge). The join makes one edge of the pieces at both of the split's
/// ends, and one edge takes one size: chain edges asked at different sizes there are left apart.
///
/// # Errors
/// Those of the topology walks.
fn one_size(b: &Brep, split: &SeamSplit, edges: &[EdgeId], reach: &[f64]) -> Result<bool> {
    if reach.len() == 1 {
        return Ok(true);
    }
    for &v in &split.ends {
        let mut sizes = Vec::new();
        for x in vertex::edges(b, v, None)? {
            if let Some(r) = edges
                .iter()
                .position(|&y| y == x)
                .and_then(|i| reach.get(i))
            {
                sizes.push(r.to_bits());
            }
        }
        if !sizes.first().is_none_or(|q| sizes.iter().all(|r| r == q)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The faces of the seam edges at vertex `at` other than `e` and `n` (each with both its sides
/// on one face).
///
/// # Errors
/// Those of the topology walks and the seam test.
fn seam_faces_at(
    k: &Kernel,
    b: &mut Brep,
    at: VertexId,
    e: EdgeId,
    n: EdgeId,
) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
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
    Ok(faces)
}

/// The chain edge `e` continued across its end `at` where a seam split ([`seam_split`]: two
/// faces on one closed cone or cylinder that its seam splits apart) cuts it: `at`'s only other
/// edges are the split's edge and N, `e` between one of the split's faces and a face P, N
/// between the other and P, G1 at `at` (within `ang_tol_deg`). N and the split; `None`
/// otherwise, for a closed `e`, and where the split cannot be read (a seam is only the
/// surface's parameterisation: the chain is then blended across it as it is).
///
/// # Errors
/// A cancellation of reading the split; those of the topology walks and the tangent test.
fn across_seam_split(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<(EdgeId, SeamSplit)>> {
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let at_edges = vertex::edges(b, at, None)?;
    if at_edges.len() != 3 || !at_edges.contains(&e) {
        return Ok(None);
    }
    for &x in &at_edges {
        if x == e {
            continue;
        }
        let Some(&n) = at_edges.iter().find(|&&y| y != e && y != x) else {
            continue;
        };
        // a seam split lies between two faces on cones or on spheres ([`split_of`] reads the
        // rest)
        if !on_cones_or_spheres(b, x)? {
            continue;
        }
        let split = match split_of(k, b, x) {
            Ok(Some(split)) => split,
            Err(c) if c.is_cancelled() => return Err(c),
            Ok(None) | Err(_) => continue,
        };
        if edge::is_closed(b, n)? {
            continue;
        }
        let [f, g] = split.faces;
        let (on_e, on_n) = (edge::faces(b, e, None)?, edge::faces(b, n, None)?);
        // the face beside `face` across an edge on `on`, neither of the split's faces
        let beside = |on: &[FaceId], face: FaceId| match on {
            [p, q] if *q == face && *p != f && *p != g => Some(*p),
            [p, q] if *p == face && *q != f && *q != g => Some(*q),
            _ => None,
        };
        let across = |one: FaceId, other: FaceId| {
            beside(&on_e, one).is_some_and(|p| beside(&on_n, other) == Some(p))
        };
        if !(across(f, g) || across(g, f)) {
            continue;
        }
        let (g1, _) = crate::blend::fillet_corner::p1::test_g1_continuity(
            k,
            b,
            Some(at),
            Some(e),
            Some(n),
            ang_tol_deg,
        )?;
        if g1 {
            return Ok(Some((n, split)));
        }
    }
    Ok(None)
}

/// Edge `x` as a seam split on a cone or cylinder ([`seam_split`]) or on a sphere
/// ([`sphere_seam_split`]), by its faces' surface; `None` for any other edge, and where the
/// split cannot be read (a seam is only the surface's parameterisation: the chain is then
/// blended across it as it is).
///
/// # Errors
/// A cancellation of reading the split.
fn split_of(k: &Kernel, b: &mut Brep, x: EdgeId) -> Result<Option<SeamSplit>> {
    let sphere = match edge::faces(b, x, None)?.first() {
        Some(&f) => matches!(
            b.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Sphere(_))
        ),
        None => return Ok(None),
    };
    let read = if sphere {
        sphere_seam_split(k, b, x, &[])
    } else {
        seam_split(k, b, x, &[])
    };
    match read {
        Ok(split) => Ok(split),
        Err(c) if c.is_cancelled() => Err(c),
        Err(_) => Ok(None),
    }
}

/// Whether edge `x` lies between two faces on cones, or two on spheres.
///
/// # Errors
/// Those of reading the faces.
fn on_cones_or_spheres(b: &Brep, x: EdgeId) -> Result<bool> {
    let (mut cones, mut spheres) = (true, true);
    for f in edge::faces(b, x, None)? {
        let kind = b.face(f)?.surface.as_ref().map(Surface::kind);
        cones &= matches!(kind, Some(SurfaceKind::Cone(_)));
        spheres &= matches!(kind, Some(SurfaceKind::Sphere(_)));
    }
    Ok(cones || spheres)
}

/// Not upstream (solidcraft#20980): the seam splits beside chain edge `e` at its end `at`: for
/// each other edge S at `at` not of the chain `edges`, proved no longer than `reach`, each seam
/// split X ([`split_of`]) at S's other end whose faces include a face of both `e` and S, the
/// face the blend rolls on, which X narrows to a strip as wide as S. Joined, the strip is the
/// face again and S runs on to the next edge, so the blend's rails end on it.
/// - Where the chain runs on through `at` into another of its edges (a corner of the chain):
///   every such split.
/// - At an end of the chain: only a split that runs from S's far end up to the chain
///   (solidcraft#26811). The chain, S and X then close the face off as a wedge with its tip
///   on the chain, and a rail that passes S's far end has no edge of the wedge to end on. Any
///   other split there is left: the round ends on, or rolls over, the faces past it
///   (solidcraft#17345).
///
/// # Errors
/// Those of the topology walks, the length enclosure and of reading a split.
fn splits_beside(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<Vec<SeamSplit>> {
    let mut found = Vec::new();
    let through = vertex::edges(b, at, None)?;
    let corner = through.iter().any(|&x| x != e && edges.contains(&x));
    let on_e = edge::faces(b, e, None)?;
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
            if x == side || edges.contains(&x) || !on_cones_or_spheres(b, x)? {
                continue;
            }
            let narrows = edge::faces(b, x, None)?
                .iter()
                .any(|f| on_e.contains(f) && on_side.contains(f));
            if !narrows {
                continue;
            }
            let Some(split) = split_of(k, b, x)? else {
                continue;
            };
            // at an end of the chain, only a split that runs up to the chain
            let mut to_chain = corner;
            for &v in &split.ends {
                if to_chain {
                    break;
                }
                to_chain = v != far && vertex::edges(b, v, None)?.iter().any(|y| edges.contains(y));
            }
            if to_chain {
                beside.push(split);
            }
        }
        if !beside.is_empty() && no_longer_than(k, b, side, reach)? {
            found.extend(beside);
        }
    }
    Ok(found)
}

/// The chain edge `e` continued across its end `at` where the seam of a face F on a cone or
/// cylinder touches the chain there: `at`'s other edges are N and two seam edges of F (each
/// with both its sides on F: the seam runs on through `at`, and F lies on both sides of it
/// there; a cone has one seam line, so they are one seam), `e` and N both between F and one
/// other face, G1 at `at` (within `ang_tol_deg`). N and F; `None` otherwise, and for a closed
/// `e` or N.
///
/// # Errors
/// Those of the topology walks, the seam test and the tangent test.
fn seam_touch(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<(EdgeId, FaceId)>> {
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let at_edges = vertex::edges(b, at, None)?;
    if at_edges.len() != 4 || !at_edges.contains(&e) {
        return Ok(None);
    }
    let mut seams: Vec<FaceId> = Vec::new();
    let mut next: Vec<EdgeId> = Vec::new();
    for &x in &at_edges {
        if x == e {
            continue;
        }
        let on = edge::faces(b, x, None)?;
        match on.as_slice() {
            [f] if edge::is_seam(k, b, x)? => seams.push(*f),
            _ => next.push(x),
        }
    }
    let ([f, g], [n]) = (seams.as_slice(), next.as_slice()) else {
        return Ok(None);
    };
    let (f, n) = (*f, *n);
    if f != *g || edge::is_closed(b, n)? {
        return Ok(None);
    }
    if !matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Cone(_))
    ) {
        return Ok(None);
    }
    let mut on_e = edge::faces(b, e, None)?;
    let mut on_n = edge::faces(b, n, None)?;
    on_e.sort();
    on_n.sort();
    let two = matches!(on_e.as_slice(), [p, q] if p != q);
    if !two || on_e != on_n || !on_e.contains(&f) {
        return Ok(None);
    }
    let (g1, _) = crate::blend::fillet_corner::p1::test_g1_continuity(
        k,
        b,
        Some(at),
        Some(e),
        Some(n),
        ang_tol_deg,
    )?;
    Ok(g1.then_some((n, f)))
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
