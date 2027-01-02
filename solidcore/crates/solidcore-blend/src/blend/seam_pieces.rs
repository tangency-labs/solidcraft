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
//! - A sphere: turned about its axis too, but into the middle of the chain's longest edge, not
//!   into the gap ([`ball_turned_mid_chain`], solidcraft#32241).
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
//! A split whose own edge is a seam laid on the surface, or whose faces go all the way round, is
//! read by [`wrapping_split`]: the seam goes into the gap the two faces' other edges leave, and
//! between their vertices only where they leave none (solidcraft#32169, solidcraft#31044).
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
//! no edge of the wedge to end on (solidcraft#26811). At an end of the chain a split of the
//! face the round ends on, beside the chain, is joined too: a channel whose seam lies 0.02
//! past where it leaves the face a socket's rim lies on is a sliver there, its edge on the
//! socket 0.025 long, and the rim's round runs on along the channel past it (solidcraft#21939).
//!
//! What such a split is asked of is told by where the blend ends, not by the side edge's length: a
//! side edge that leaves the chain at a slant is longer than its far end is away, and a blend
//! between the two sizes ended past the split ([`reaches`], solidcraft#32239).
//!
//! **A split point.** The plain start of a closed intersection curve can split an edge too, with
//! no seam there ([`across_split_point`]): a ball's rim on a plate is split at its +X point by
//! the ball's seam and at its +Y point by the circle's own start. The blend reaches a split point
//! on a side edge at the chain's corner or end as it reaches a seam split there, and its rail
//! cannot pass it: it is taken out, the two pieces one edge (solidcraft#32240).
//!
//! **A ball's rim.** At its split points, the seam's end and the plain one, the rim is blended in
//! pieces of any length, 0.0005 mm too, where the form that cuts the rim runs away from it. Only
//! where that form comes back over the blend's cross-section at the split point ([`section_cut`])
//! does the blend end on the next piece, and is refused: the plain split point is taken out then,
//! and the ball's seam turned (solidcraft#32241). A plain split point on any other picked rim is
//! left: a rod's end rounded by its length has the rod's foot just within the cross-section.
//!
//! **A chamfer that does not hold its setback across a seam.** Where a chamfer held at every
//! station is refused as it stands, it is built once more with the seams cleared
//! ([`with_seams_cleared`]) before anything else takes its place (solidcraft#38020). Then two
//! picked pieces that a cylinder's or cone's seam alone splits are joined whatever their length,
//! and a face whose seam lies where a chamfer's end can run over it is turned too
//! ([`seams_under_end`]): a hole's rim on a slanted flat face, picked up to the face's edge, with
//! the hole's seam on the rim of the face past it. How far the end runs there is not asked: past
//! a slanted face's edge it runs on along the hole's wall until it leaves the face beside, many
//! times its setback, and the refusal has told already that the chamfer does not hold with the
//! seam where it is. A chamfer that builds as it stands is not touched, and one with no such
//! seam is not built a second time ([`watching_seams_to_clear`]): the proof of its surface,
//! which can take seconds, would only be refused again (solidcraft#41144).
//!
//! **A piece that is not picked.** Where a picked edge ends at a seam split's vertex and its
//! curve runs on into a piece that is not picked ([`across_seam_split`]), the split is joined
//! whatever the pieces' length: the two are one edge that the seam alone splits, no blend ends
//! in the middle of a smooth edge, and the session runs a picked edge on across a seam's own
//! vertex in the same way (`runs_on_across_seams`, #2864). The picked edge is then the whole
//! edge (solidcraft#26811).
//!
//! **A seam inside the band.** A cylinder's straight seam, or split, between two longer pieces
//! that no contact line of the blend crosses ([`seam_inside_band`], solidcraft#34107) is taken
//! off the chain too, but only for a blend refused with the seam left where it is
//! ([`with_band_seams`]).
//!
//! **A seam at a corner of the chain.** A cylinder's seam can end just where the chain runs on
//! smoothly from one edge into another, the face across changing there ([`seam_at_corner`],
//! solidcraft#41015): the foot of a post beside a rounded rim runs on from the flat onto the
//! round, and the post turned so that its seam stands on that point adds an edge to a corner
//! that has three without it. The foot's round got one contact of its section from the corner
//! and the other from the ball there, and no face closed. No piece is cut off, so none is
//! joined: the seam is only moved away, as above, and only for a blend refused with it left
//! ([`with_band_seams`]) whose chain has no seam inside its band. Another part may touch the
//! cylinder along that seam's ruling and share the seam's edge there (the lower end of a mug's
//! ear, solidcraft#14549, whose upper end's tips are such a corner): with the seam moved away
//! for good, that edge is a loop of the cylinder's face that bounds nothing, and is taken off
//! the face as [`crate::blend::chain_seams::turn_seams_for_good`] takes it off.
//!
//! The Roll-over's second pass does the same for its cylinders
//! ([`crate::blend::blend_corner::rollover::chain_off_seams`], #19505). The seam is not put back
//! after the blend: put back, it would split the blend's rail on the face at the old seam's
//! line, as close to the corner as the piece was.
//!
//! **A ball's poles.** A pole of a ball is its parameterisation too, and a blend whose contact
//! line passes one is refused at any size past it: the rim of a bore that runs on a slant through
//! a ball's centre has the pole on the ball's face beside it. For a blend
//! refused every other way the ball is placed again about its centre ([`with_poles_off`]), its
//! axis square to the rim, its poles in the middle of what the rim surrounds and opposite it
//! ([`poles_off_rim`]). Its seam then meets the rim in the middle of an edge, as after any other
//! turn of a ball here.
//!
//! **Which pieces.** A chain edge that ends at a seam's vertex where the chain runs on into its
//! next piece across the seam ([`side_edgeuse_across_seam_vertex`]: the only other edge there
//! is the seam, the two pieces G1 between the same two faces; or [`across_seam_split`]: the
//! only other edge there is a seam split's, the two pieces G1 between one face and the
//! split's two), the two asked at one reach and
//! one of them proved no longer than it ([`Curve::proved_length_at_most`]), or than the reach
//! of the chain's corner at its other end ([`corner_reach_factor`]: a ball against the walls of
//! two chain edges meeting at an angle a touches each r cot(a / 2) from their vertex), or ending
//! there in a cusp with another chain edge ([`within_corner_reach`]: the blends of a line
//! running tangentially into an arc of radius R, the face between them narrowing to nothing,
//! cross R acos((R - d) / (R + d)) from the tangent point, about 2 sqrt(d R) for a small d, which
//! no multiple of the size bounds). The next piece across a seam's own vertex need not be
//! picked where it ends in such a cusp and the session runs the picked edge on into it
//! (`runs_on_across_seams`, #2864): it is blended at that edge's size along its side, and the
//! gap the seam is turned into is the one it leaves with the chain. An unpicked piece that ends
//! in no cusp is left, short or not: no edge of the chain meets it there, and the round of a
//! fin's top edge on a tube, the tube's seam in the plane of the fin's side, is the Roll-over's,
//! which turns the seam and puts it back (#19505). A post joined to a rounded bar in a second
//! boolean, its seam ending on its foot 35.13 degrees from where a top rim runs tangentially into
//! the foot, had the foot blended in two pieces there, the piece between the seam and the rim not
//! picked: the chamfers came out with four faces more or were refused (solidcraft#36264). A
//! boss's seam 0.70 mm short of a pocket's side wall, the boss's floor edge meeting the wall's at
//! 48.19 degrees, lies within the corner's reach from a round of 0.313: the corner's round runs
//! on past the seam into the piece across it, which the piece's own round does not reach, and
//! rounds of 0.35 to 0.55 were refused (solidcraft#30374). A chain whose pieces at a seam are all
//! longer, or asked at different sizes (joined, they are one edge,
//! which takes one size), or chamfered along different sides (one along the seam's face, the
//! other along the face across: one edge runs along one face), is blended as before: the Join
//! at the seam holds. A face's seam is turned whole, and [`turn_seam`] joins the pieces at every
//! vertex the seam ended at: a face with such a pair at any of its seam's vertices, or a touch
//! whose next piece the blend does not cover (below), is not turned.
//!
//! **A foot refused in pieces.** A boss's foot that hangs over one side of its plate is split by
//! the boss's seam into two long pieces, and the Join between them does not hold where the blend
//! runs off the plate past another side: that side's wall, carried on, trims the blend of one
//! edge whose rail leaves the face and comes back ([`crate::blend::fillet_solver::p5`]), and here
//! a piece's rail ends off the face, or the next piece is a second blend that adds material. Such
//! a blend is built once more with the seam off its concave edges, however long their pieces
//! ([`PieceLength::AnyConcave`], solidcraft#32172). A ball's foot keeps its pieces: its seam
//! goes to the middle of the chain, not into the gap.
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
//! **Seams of both faces at one vertex.** Where the seams of both the chain's faces end at the
//! chain's vertex (two tubes mitred, both tubes' seams on the mitre's plane, so the mitre's half
//! is two edges there: [`across_seams`]), no seam alone splits the chain, and the session blends
//! the two pieces as two faces joined there. Both faces, cylinders, have their seams turned
//! through the chain's end ([`chain_end`], [`cylinder_seam_through`]) rather than into the
//! middle of the gap: the end is a vertex already, so the new seam splits no other edge of the
//! face (the middle of the gap is often where the other half of the mitre runs). The second turn
//! leaves the vertex joining the pieces alone, and [`turn_seam`] joins them: one edge, one blend
//! face. Taken whatever the pieces' length, asked at one size and along one side as above.
//!
//! Deviations: not a port. No recursion.
//!
//! [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
//! [`spline_seam_at`]: crate::surface::spline_seam::spline_seam_at
//! [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap

use crate::blend::blend_corner::end::{side_edgeuse_across_seam_vertex, SIDE_EDGE_CHAIN_STEPS};
use crate::blend::carried_face::face_normal_at;
use crate::blend::chain_seams::{analytic_seam_in_gap, is_wide_gap, spline_seam_in_gap};
use crate::blend::fillet_corner::g1::ignored;
use crate::blend::fillet_executive::p2::RunOn;
use crate::blend::fillet_executive::session::runs_on_across_seams;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::certified::gamma;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, BIG_DOUBLE};
use crate::query::api_queries::{edge_plane_crossings, PlaneCrossing};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p3;
use crate::topology::brep::seam_turn::{
    angle_about, cone_seam_in_vertex_gap, join_across_seam, join_split_ends, seam_split,
    sphere_placed, sphere_seam_split, swept_ruling_split, turn_seam, turned_by,
    wrapping_cone_seam_split, SeamSplit,
};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The most halvings a piece's certified length takes ([`Curve::proved_length_at_most`]).
///
/// [`Curve::proved_length_at_most`]: crate::curve::curve::Curve::proved_length_at_most
const LENGTH_PIECES: usize = 256;

/// Which pieces of a chain, asked at one size along one side, are taken off the seam between them
/// (module docs, "Which pieces").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceLength {
    /// Those the blend's reach makes too short for the Join at the seam.
    Short,
    /// Those, and concave ones of any length: for a blend refused with them apart (module docs,
    /// "A foot refused in pieces").
    AnyConcave,
}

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
    length: PieceLength,
) -> Result<Option<Vec<(usize, EdgeId)>>> {
    let Pieces {
        faces,
        corners,
        splits,
        run_on,
        through,
        joins,
        points,
        poles,
    } = pieces(k, b, edges, reach, along, length)?;
    if faces.is_empty()
        && poles.is_empty()
        && splits.is_empty()
        && through.is_empty()
        && joins.is_none()
        && points.is_empty()
    {
        return Ok(None);
    }
    // each chain edge's faces, middle, and original trimmed curve, for the edge(s) that take its place
    let mut marks = Vec::new();
    for &e in edges {
        let mut on = edge::faces(b, e, None)?;
        on.sort();
        let geom = edge::curve(b, e)?.map(|c| (c.clone(), b.edge(e).map(|ed| ed.interval)));
        let curve = match geom {
            Some((c, Ok(ivl))) => Some((c, ivl)),
            Some((_, Err(err))) => return Err(err),
            None => None,
        };
        marks.push(EdgeMark {
            faces: on,
            mid: middle(k, b, e)?,
            curve,
        });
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
        let Some(split) = split_across(k, b, found.edge)? else {
            continue;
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
        let at_corner = corners.contains(&f);
        let f = joined_into(&joined, f);
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        // a turn before may have joined pieces of the chain on this face, its old seam's
        // pieces now one edge: the gap is read from the chain's edges still on `b` (a bored
        // ball's rim, split by the bore's seam and the ball's: once the bore's seam is turned
        // its two pieces are one edge, and the ball's face was read with the gone piece, "edge
        // not found"; a turned cup's outer and inner wall, solidcraft#35655)
        let present: Vec<EdgeId> = live
            .iter()
            .copied()
            .filter(|&e| b.edge(e).is_ok())
            .collect();
        let turned = if matches!(surface.kind(), SurfaceKind::Cone(_) | SurfaceKind::Torus(_)) {
            // where such seams are left, the gone piece is read too: the turn fails, and with it
            // all of them, and the caller blends the body as it is
            let joined = present.len() < live.len();
            let read = if joined && !turns_seam() {
                &live
            } else {
                &present
            };
            turned_about_axis(k, b, f, read)?
        } else if matches!(surface.kind(), SurfaceKind::Sphere(_)) {
            ball_turned_mid_chain(k, b, f, &present)?
        } else {
            spline_seam_in_gap(k, b, f, &present)?
        };
        let Some(turned) = turned else {
            continue;
        };
        turn_seam(k, b, f, turned)?;
        moved = true;
        // the whole seam left its ruling for good: an edge another part shared with it there
        // now bounds nothing on this face (module docs, "A seam at a corner of the chain")
        if at_corner {
            p3::edit_brep(k, b, |k, b, scope| {
                p3::remove_slit_loops_where_solids_touch(k, b, scope.env).map(|_| ())
            })?;
        }
    }
    for (f, placed) in poles {
        turn_seam(k, b, joined_into(&joined, f), placed)?;
        moved = true;
    }
    // seams that end together at a vertex the chain runs on through, each turned through the
    // chain's end: the last turn leaves the vertex joining the two pieces alone, and joins them
    for (f, p) in through {
        let f = joined_into(&joined, f);
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        let Some(seam) = seam_point(k, b, f)? else {
            continue;
        };
        let Some(turned) = cylinder_seam_through(k, &surface, seam, p)? else {
            continue;
        };
        turn_seam(k, b, f, turned)?;
        moved = true;
    }
    // the pieces of a half of a mitre that meet alone at a vertex inside it, joined: one edge,
    // one blend face (each face's trims made again for the joined edge)
    if let Some(([f, g], at)) = joins {
        let at: Vec<VertexId> = at
            .into_iter()
            .filter(|v| b.vertex_list().contains(v))
            .collect();
        if !at.is_empty() {
            join_split_ends(k, b, joined_into(&joined, f), &at)?;
            join_split_ends(k, b, joined_into(&joined, g), &[])?;
            moved = true;
        }
    }
    // the split points of the chain and of the side edges beside it, taken out on a copy as the
    // seam splits are: one that does not join leaves its edges as they are
    for (v, reach) in points {
        k.check_cancelled(OP)?;
        if !b.vertex_list().contains(&v) {
            continue;
        }
        let [at, next] = *vertex::edges(b, v, None)?.as_slice() else {
            continue;
        };
        // read again on the chain as it is now
        if let Some(reach) = reach {
            if ends_meet(b, at, next, v, reach)? {
                continue;
            }
        }
        let mut trial = b.clone_standing_for_self_keeping_definitions()?;
        let on = edge::faces(b, at, None)?;
        match join_point(k, &mut trial, &on, v) {
            Ok(true) => {
                *b = trial;
                moved = true;
            }
            Err(c) if c.is_cancelled() => return Err(c),
            Ok(false) | Err(_) => {}
        }
    }
    if !moved {
        return Ok(None);
    }
    Ok(Some(on_b_now(k, b, edges, &marks, &joined)?))
}

/// Split point `v` of `b` ([`across_split_point`]), between two edges of the two faces `on`,
/// taken out and the two edges joined ([`join_split_ends`]), each face's trims made again for the
/// joined edge. Whether it was taken out.
///
/// # Errors
/// Those of the joins.
fn join_point(k: &mut Kernel, b: &mut Brep, on: &[FaceId], v: VertexId) -> Result<bool> {
    let mut ends: &[VertexId] = &[v];
    for &f in on {
        join_split_ends(k, b, f, ends)?;
        ends = &[];
    }
    Ok(!b.vertex_list().contains(&v))
}

/// Saved pre-turn metadata for one chain edge, used by [`on_b_now`] to locate the edge(s)
/// that replaced it after joining across an old seam or splitting across a new one.
struct EdgeMark {
    faces: Vec<FaceId>,
    mid: Option<Point3>,
    curve: Option<(Curve, Extent1d)>,
}

/// Each chain edge of `edges` as it is on `b` now, with its place in `edges` (as
/// [`chain_off_short_seam_pieces`] returns them): an edge still on `b`, or the edge(s) between its
/// faces `marks` (followed through the joins `joined`) through its middle or lying on its original
/// trimmed curve (when a new seam splits a long chain edge into two pieces); one taken out by a
/// join that another chain edge's place already holds is left out.
///
/// # Errors
/// Those of the topology walks and the closest point.
fn on_b_now(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    marks: &[EdgeMark],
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
    for &i in &gone {
        let Some(EdgeMark {
            faces: on,
            mid: Some(at),
            ..
        }) = marks.get(i)
        else {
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
    // When a moved seam splits a chain edge that wraps the full turn into multiple pieces,
    // the edge's single midpoint lands on only one piece; recover any newly created sibling
    // piece whose own midpoint lies on a chain edge's original trimmed curve (one of the pieces
    // may keep the edge's id).
    let mut curves = Vec::new();
    for (i, mark) in marks.iter().enumerate() {
        if let Some((curve, ivl)) = &mark.curve {
            let mut on: Vec<FaceId> = mark.faces.iter().map(|&f| joined_into(joined, f)).collect();
            on.sort();
            curves.push((i, on, curve, ivl));
        }
    }
    for &x in &now {
        if left.iter().any(|&(_, y)| y == x) || edges.contains(&x) {
            continue;
        }
        let mut faces = edge::faces(b, x, None)?;
        faces.sort();
        if curves.iter().all(|(_, on, ..)| *on != faces) {
            continue;
        }
        let Some(mid_x) = middle(k, b, x)? else {
            continue;
        };
        let near = b.tolerance().max(b.edge(x)?.tolerance);
        for &(i, _, curve, ivl) in curves.iter().filter(|(_, on, ..)| *on == faces) {
            let dropped = curve.drop_point(
                k,
                ivl,
                mid_x,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success
                && curve.evaluate_point(k, dropped.parameter)?.distance(mid_x) <= near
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
/// `edges` (`reach` and `length` as it takes them): each seam's face at a vertex where the seam
/// cuts off a piece of the chain that `length` names (whatever its surface) or touches the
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
    length: PieceLength,
) -> Result<Vec<FaceId>> {
    let Pieces {
        mut faces,
        splits,
        through,
        joins,
        points,
        poles,
        ..
    } = pieces(k, b, edges, reach, &[], length)?;
    faces.extend(poles.into_iter().map(|(f, _)| f));
    for (v, _) in points {
        if let Some(&at) = vertex::edges(b, v, None)?.first() {
            faces.extend(edge::faces(b, at, None)?);
        }
    }
    if let Some((pair, _)) = joins {
        for f in pair {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    for split in splits {
        faces.extend(split.faces);
    }
    for (f, _) in through {
        if !faces.contains(&f) {
            faces.push(f);
        }
    }
    Ok(faces)
}

/// The seams a chain is taken off ([`pieces`]).
#[derive(Default)]
struct Pieces {
    /// Each face whose seam edge (both its sides on the face) cuts off a short piece, or whose
    /// seam touches the chain ([`seam_touch`]) or stands on a corner of it ([`seam_at_corner`]).
    faces: Vec<FaceId>,
    /// Those of `faces` taken for a seam that stands on a corner of the chain.
    corners: Vec<FaceId>,
    /// Each seam split ([`seam_split`]) whose edge cuts off a short piece.
    splits: Vec<SeamSplit>,
    /// Each next piece past a touching seam that is not picked, one the session runs a picked
    /// edge on into.
    run_on: Vec<EdgeId>,
    /// Each cylinder face whose seam ends, with the other face's, at a vertex the chain runs on
    /// through ([`across_seams`]), and the chain's end its seam is turned through.
    through: Vec<(FaceId, Point3)>,
    /// A half of a mitre's two faces and the vertices inside it where only two of its pieces
    /// meet ([`tip_turns`]): joined once the seams are turned.
    joins: Option<([FaceId; 2], Vec<VertexId>)>,
    /// Each split point ([`across_split_point`]) that cuts off a short piece of the chain, with
    /// how far the blend reaches there, or that the blend reaches on a side edge at the chain's
    /// end ([`splits_beside`]).
    points: Vec<(VertexId, Option<f64>)>,
    /// Each ball beside the chain whose axis is not square to it, and the ball placed so
    /// ([`poles_off_rim`]).
    poles: Vec<(FaceId, Surface)>,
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
    length: PieceLength,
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
    let cleared = seams_cleared();
    // every edge's size: the name reach is one edge's size further down
    let reaches = reach;
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut out = Pieces::default();
    // a half of a mitre between two tubes, asked at one size along one side: both seams through
    // one of its ends ([`tip_turns`]), before the rules below
    let one_size = reach
        .iter()
        .all(|r| reach.first().is_some_and(|q| q.to_bits() == r.to_bits()));
    let one_side = along.iter().all(|f| along.first() == Some(f));
    if one_size && one_side {
        if let Some(tips) = tip_turns(k, b, edges)? {
            out.through = tips.turns;
            if !tips.joins.is_empty() {
                out.joins = Some((tips.faces, tips.joins));
            }
        }
    }
    // the pieces the session runs a picked edge on into across seams' vertices (#2864), each
    // blended at that edge's size along its side, as found within the kernel's angular
    // tolerance; read once, where a seam touches the chain
    let mut run_ons: Option<Vec<RunOn<EdgeId>>> = None;
    // the faces whose seam a turn must not join at one of its vertices: the pieces there asked
    // at different sizes or along different sides, or a touch's next piece neither picked nor
    // run on into
    let mut apart: Vec<FaceId> = Vec::new();
    // the faces whose seam stands on a corner of the chain ([`seam_at_corner`]), taken only where
    // no seam inside the band is: a chain with both is built as with that one alone
    let mut at_corners: Vec<FaceId> = Vec::new();
    let mut band_taken = false;
    for (i, &e) in edges.iter().enumerate() {
        let Some(&eu) = edge::edgeuses(b, e, None, None)?.first() else {
            continue;
        };
        // a ball that cannot be read is left; only a cancel is an error
        let placed = match poles_off_rim(k, b, e) {
            Err(c) if c.is_cancelled() => return Err(c),
            placed => placed.unwrap_or_default(),
        };
        if !placed.is_empty() && poles_taken() {
            for (f, placed) in placed {
                if !out.poles.iter().any(|(g, _)| *g == f) {
                    out.poles.push((f, placed));
                }
            }
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        for at in [start, end].into_iter().flatten() {
            if let Some(r) = reach_of(i) {
                if watching_seams() {
                    // one it can't read is not known to be none: the blend is run cleared
                    if seams_under_end(k, b, e, at, edges).map_or(true, |found| !found.is_empty()) {
                        note_seam_to_clear();
                    }
                }
                if cleared {
                    for f in seams_under_end(k, b, e, at, edges)? {
                        if !out.faces.contains(&f) {
                            out.faces.push(f);
                        }
                    }
                }
                let (splits, points) = splits_beside(k, b, e, at, edges, r)?;
                for v in points {
                    if !out.points.iter().any(|&(p, _)| p == v) {
                        out.points.push((v, None));
                    }
                }
                for split in splits {
                    if asked_at_one_size(b, &split, edges, reaches)?
                        && asked_at_one_side(b, &split, edges, along)?
                        && !out.splits.iter().any(|s| s.edge == split.edge)
                    {
                        out.splits.push(split);
                    }
                }
            }
            // a seam standing on a corner of the chain, for a blend refused with it left
            if band_seams_asked() {
                // a check that fails says no, as a band's does: this is asked of every blend, those
                // that build too
                let stands = match seam_at_corner(k, b, e, at, edges, tol_deg) {
                    Err(c) if c.is_cancelled() => return Err(c),
                    stands => stands.unwrap_or(None),
                };
                if let Some(f) = stands {
                    if taken_where_refused() && !at_corners.contains(&f) {
                        at_corners.push(f);
                    }
                }
            }
            // seams of both faces ending at one vertex the chain runs on through: every seam
            // there is turned through the chain's end, whatever the pieces' length
            if let Some(n) = across_seams(k, b, e, at, tol_deg)? {
                let Some(j) = edges.iter().position(|&x| x == n) else {
                    continue;
                };
                let one_size = reach_of(j)
                    .is_some_and(|r| reach_of(i).is_some_and(|q| q.to_bits() == r.to_bits()));
                let one_side = match (along.get(i), along.get(j)) {
                    (Some(p), Some(q)) => p == q,
                    _ => true,
                };
                if !(one_size && one_side) {
                    // a turn scheduled elsewhere must not join these pieces either
                    apart.extend(seam_faces_at(k, b, at, e, n)?);
                    continue;
                }
                let Some(end) = chain_end(b, edges, e, n, at)? else {
                    continue;
                };
                let seam_faces = seam_faces_at(k, b, at, e, n)?;
                let mut cylinders = true;
                for &f in &seam_faces {
                    cylinders &= b.face(f)?.surface.as_ref().is_some_and(is_cylinder);
                }
                if !cylinders {
                    continue;
                }
                let p = vertex::point(b, end)?;
                for f in seam_faces {
                    if !out.through.iter().any(|&(g, _)| g == f) {
                        out.through.push((f, p));
                    }
                }
                continue;
            }
            // whether N is the next piece across the seam's own vertex
            let mut own_seam = false;
            let (n, split, touch) = match side_edgeuse_across_seam_vertex(k, b, eu, at, tol_deg)? {
                Some(next) => match eu1::edge(b, next)? {
                    Some(n) => {
                        own_seam = true;
                        (n, None, None)
                    }
                    None => continue,
                },
                None => match across_seam_split(k, b, e, at, tol_deg)? {
                    Some((n, split)) => (n, Some(split), None),
                    None => match seam_touch(k, b, e, at, tol_deg)? {
                        Some((n, f)) => (n, None, Some(f)),
                        // on a ball's rim only: a rod's rim holds its pieces (solidcraft#26082)
                        None if !on_ball(b, e)? => continue,
                        None => match across_split_point(k, b, e, at, tol_deg)? {
                            Some(n) => (n, None, None),
                            None => continue,
                        },
                    },
                },
            };
            // two pieces joined are one edge, which takes one size; past a seam that touches
            // the chain, or ends on it with a cusp of the chain at the next piece's other end,
            // the next piece may be one the session runs a picked edge on into, which takes that
            // edge's size and side
            let j = match edges.iter().position(|&x| x == n) {
                Some(j) => j,
                None if touch.is_some() || own_seam => {
                    // across the seam's own vertex only a piece that ends in a cusp with the
                    // chain: any other is blended past the seam as before
                    if own_seam && !ends_in_cusp(k, b, n, at, edges, tol_deg)? {
                        continue;
                    }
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
                        if asked_at_one_size(b, &split, edges, reaches)?
                            && asked_at_one_side(b, &split, edges, along)?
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
            // a ball's rim holds pieces of any length at its split points, but where a form
            // beside it comes back over the cross-section there
            let seam_faces = seam_faces_at(k, b, at, e, n)?;
            let mut ball = split.is_none() && seam_faces.is_empty();
            let mut cones = !seam_faces.is_empty();
            for &f in &seam_faces {
                let kind = b.face(f)?.surface.as_ref().map(Surface::kind);
                ball |= matches!(kind, Some(SurfaceKind::Sphere(_)));
                cones &= matches!(kind, Some(SurfaceKind::Cone(_)));
            }
            if !ball && split.is_none() && cones {
                note_seam_to_clear();
            }
            let short = if ball {
                section_cut(k, b, e, at, edges, reach)?
            } else {
                (cleared && split.is_none() && cones)
                    || within_corner_reach(k, b, e, at, edges, reach)?
                    || within_corner_reach(k, b, n, at, edges, reach)?
                    || (length == PieceLength::AnyConcave
                        && is_concave_edge(k, b, e)?
                        && is_concave_edge(k, b, n)?)
                    || (along.is_empty() && {
                        let taken = seam_in_band_taken(
                            k,
                            b,
                            [e, n],
                            at,
                            split.as_ref(),
                            &seam_faces,
                            reach,
                        )?;
                        band_taken |= taken;
                        taken
                    })
                    || within_seam_end_reach(k, b, [e, n], at, edges, reach)?
            };
            if !short {
                continue;
            }
            if let Some(split) = split {
                if asked_at_one_size(b, &split, edges, reaches)?
                    && asked_at_one_side(b, &split, edges, along)?
                    && !out.splits.iter().any(|s| s.edge == split.edge)
                {
                    out.splits.push(split);
                }
                continue;
            }
            if vertex::edges(b, at, None)?.len() == 2 {
                if !out.points.iter().any(|&(p, _)| p == at) {
                    out.points.push((at, Some(reach)));
                }
                continue;
            }
            for f in seam_faces {
                if !out.faces.contains(&f) {
                    out.faces.push(f);
                }
            }
            // a next piece the session runs on into: the blend covers it too, so the gap is
            // the one it leaves with the chain
            if !edges.contains(&n) && !out.run_on.contains(&n) {
                out.run_on.push(n);
            }
        }
    }
    if !band_taken {
        for f in at_corners {
            if !out.faces.contains(&f) {
                out.faces.push(f);
                out.corners.push(f);
            }
        }
    }
    // a face's seam is turned whole: [`turn_seam`] joins the pieces at every vertex it ended
    // at, and the joined edge takes one size and one side
    out.faces.retain(|f| !apart.contains(f));
    out.through.retain(|(f, _)| !apart.contains(f));
    // a face turned through the chain's end is not also turned into a gap
    let through = &out.through;
    out.faces.retain(|f| !through.iter().any(|(g, _)| g == f));
    // nor is a ball placed about another axis turned about its own
    out.poles.retain(|(f, _)| !apart.contains(f));
    let poles = &out.poles;
    out.faces.retain(|f| !poles.iter().any(|(g, _)| g == f));
    Ok(out)
}

/// Each ball beside chain edge `e`, placed about the axis through its centre square to the plane
/// of `e`, its seam through the middle of `e` ([`sphere_placed`]; of two balls, the second's a
/// quarter along it).
///
/// How near a pole lies is not asked: past a pole on the ball's face the contact line cannot be
/// traced, beside one off the face `e` turns sharply in the ball's parameters, and a shallow
/// blend's corner fails with one farther off still. Only a refused blend is built once more, on
/// the same ball. A ball whose axis is square to that plane already (within the kernel's angular
/// tolerance) is left, its poles as far from `e` as they can be. So is one with a procedural
/// definition, and any beside an `e` whose plane cannot be read (its middle on the line through
/// two other points of it).
///
/// # Errors
/// Those of the topology walk, the curve evaluation and of placing the ball.
fn poles_off_rim(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<(FaceId, Surface)>> {
    let mut found = Vec::new();
    for f in edge::faces(b, e, None)? {
        let Some(SurfaceKind::Sphere(ball)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let ball = ball.clone();
        let position = *ball.base.position();
        let (Some(curve), interval) = (edge::curve(b, e)?.cloned(), b.edge(e)?.interval) else {
            continue;
        };
        let defined = b.face(f)?.surface.as_ref();
        if defined.is_some_and(|s| s.procedural_definition().is_some()) {
            continue;
        }
        let at = |t| curve.evaluate_point(k, interval.evaluate(t));
        let (first, mid, last) = (at(0.25)?, at(0.5)?, at(0.75)?);
        let Ok(axis) = (mid - first).cross(last - mid).unitize() else {
            continue;
        };
        let sine = det::sin(k.tolerances.ang_tol_deg.to_radians());
        if axis.cross(position.z_axis()).length() <= sine {
            continue;
        }
        // where both faces are balls, their seams meet `e` apart
        let out = if found.is_empty() { mid } else { first } - position.origin();
        let Ok(x) = (out - axis * out.dot(axis)).unitize() else {
            continue;
        };
        found.push((f, sphere_placed(k, &ball, x, axis.cross(x))?));
    }
    Ok(found)
}

/// The cylinders and cones of chain edge `e` whose seam a chamfer's end at `e`'s end `at` can run
/// over: `at` is an end of the chain `edges`, and a side edge there lies on the face and ends
/// where the face's seam (both its sides on the face) begins.
///
/// # Errors
/// Those of the topology walks and the seam test.
fn seams_under_end(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
) -> Result<Vec<FaceId>> {
    let mut found = Vec::new();
    let through = vertex::edges(b, at, None)?;
    if edge::is_closed(b, e)? || through.iter().any(|&x| x != e && edges.contains(&x)) {
        return Ok(found);
    }
    let on_e = edge::faces(b, e, None)?;
    for side in through {
        if side == e {
            continue;
        }
        let Some(far) = far_end(b, side, at)? else {
            continue;
        };
        let on_side = edge::faces(b, side, None)?;
        for x in vertex::edges(b, far, None)? {
            let [f] = *edge::faces(b, x, None)?.as_slice() else {
                continue;
            };
            let kind = b.face(f)?.surface.as_ref().map(Surface::kind);
            if x != side
                && !found.contains(&f)
                && on_e.contains(&f)
                && on_side.contains(&f)
                && matches!(kind, Some(SurfaceKind::Cone(_)))
                && edge::is_seam(k, b, x)?
            {
                found.push(f);
            }
        }
    }
    Ok(found)
}

/// Whether the chain `edges` at each end of seam split `split` are asked at one size (`reach`:
/// one for all, or one an edge). The join makes one edge of the pieces at both of the split's
/// ends, and one edge takes one size: chain edges asked at different sizes there are left apart.
///
/// # Errors
/// Those of the topology walks.
fn asked_at_one_size(b: &Brep, split: &SeamSplit, edges: &[EdgeId], reach: &[f64]) -> Result<bool> {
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

/// Whether the chain `edges` at each end of seam split `split` run along compatible chamfer
/// sides (`along`: empty, or one face per edge). Two chain edges at an end of `split` must share
/// the same `along` face, or both run along the two faces `split.faces` that the join merges.
fn asked_at_one_side(
    b: &Brep,
    split: &SeamSplit,
    edges: &[EdgeId],
    along: &[FaceId],
) -> Result<bool> {
    if along.is_empty() {
        return Ok(true);
    }
    for &v in &split.ends {
        let mut sides = Vec::new();
        for x in vertex::edges(b, v, None)? {
            if let Some(&f) = edges
                .iter()
                .position(|&y| y == x)
                .and_then(|i| along.get(i))
            {
                sides.push(f);
            }
        }
        if let Some(&first) = sides.first() {
            let compatible = sides
                .iter()
                .skip(1)
                .all(|&f| f == first || (split.faces.contains(&first) && split.faces.contains(&f)));
            if !compatible {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the seam at `at`, between the chain's pieces `pieces`, is taken off the chain because
/// it lies inside the blend's band ([`seam_inside_band`]): only under [`with_band_seams`]' second
/// try, else it is left where it is and only noted. A check that fails says no; only a cancel is
/// an error.
fn seam_in_band_taken(
    k: &Kernel,
    b: &mut Brep,
    pieces: [EdgeId; 2],
    at: VertexId,
    split: Option<&SeamSplit>,
    seam_faces: &[FaceId],
    reach: f64,
) -> Result<bool> {
    let [e, n] = pieces;
    let inside = match seam_inside_band(k, b, e, n, at, split, seam_faces, reach) {
        Err(c) if c.is_cancelled() => return Err(c),
        inside => inside.unwrap_or(false),
    };
    if !inside {
        return Ok(false);
    }
    Ok(taken_where_refused())
}

/// Whether a seam that a blend may be refused for is taken off its chain now
/// ([`with_band_seams`]' second try); in the first it is noted.
fn taken_where_refused() -> bool {
    match second_tries().band {
        BandSeams::Taken => true,
        BandSeams::Watching(_) => {
            set_band(BandSeams::Watching(true));
            false
        }
        BandSeams::Off => false,
    }
}

/// The closed cylinder face of the chain's edge `e` whose own seam ends at `e`'s end `at`, where
/// the chain `edges` runs on along that face into another edge, G1 with `e` within
/// `ang_tol_deg`, and the face across changes (module docs, "A seam at a corner of the chain");
/// `None` where there is none. Two pieces of one edge there have the same face across, and are
/// [`side_edgeuse_across_seam_vertex`]'s.
///
/// # Errors
/// Those of the topology walks, the seam test and an evaluation's cancellation.
fn seam_at_corner(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    ang_tol_deg: f64,
) -> Result<Option<FaceId>> {
    let on_e = edge::faces(b, e, None)?;
    let here = vertex::edges(b, at, None)?;
    let along = det::cos(ang_tol_deg.to_radians());
    for &f in &on_e {
        if !b.face(f)?.surface.as_ref().is_some_and(is_cylinder) {
            continue;
        }
        let mut seam = false;
        for &x in &here {
            seam |= edge::faces(b, x, None)?.as_slice() == [f] && edge::is_seam(k, b, x)?;
        }
        if !seam {
            continue;
        }
        let Some(back) = leaving(k, b, e, at)? else {
            continue;
        };
        for &n in &here {
            if n == e || !edges.contains(&n) {
                continue;
            }
            let on_n = edge::faces(b, n, None)?;
            if !on_n.contains(&f) || on_n.iter().all(|g| on_e.contains(g)) {
                continue;
            }
            if leaving(k, b, n, at)?.is_some_and(|on| back.dot(on) <= -along) {
                return Ok(Some(f));
            }
        }
    }
    Ok(None)
}

/// Exact closed-form check whether a straight cylinder seam edge (or cylinder [`SeamSplit`] edge)
/// at vertex `at` lies completely inside a rolling-ball blend band of radius `reach`
/// (tangency-labs/solidcraft#34107): along the seam ruling `P(t) = p0 + t d`, `t in [0, L]`,
/// the cylinder outward normal `n_f` is constant, so the rolling ball centers touching the
/// cylinder along the seam form the line segment `C(t) = (p0 + sign * reach * n_f) + t d`.
/// When the other face of `e` is a sphere, plane, or cylinder and the closed-form `[min, max]`
/// distance from `C(t)` to that surface strictly excludes the rolling-ball contact distance (with
/// a conservative Higham rounding margin), no ball of radius `reach` touching the cylinder along
/// the seam can touch the other face—so the Join rail on the cylinder cannot cross the seam edge.
#[allow(clippy::too_many_arguments)]
fn seam_inside_band(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    n: EdgeId,
    at: VertexId,
    split: Option<&SeamSplit>,
    seam_faces: &[FaceId],
    reach: f64,
) -> Result<bool> {
    let (seam_e, seam_f, exclude_faces): (EdgeId, FaceId, Vec<FaceId>) = if let Some(sp) = split {
        (sp.edge, sp.faces[0], sp.faces.to_vec())
    } else if let [f] = *seam_faces {
        let mut found = None;
        for x in vertex::edges(b, at, None)? {
            if x == e || x == n {
                continue;
            }
            if edge::faces(b, x, None)?.as_slice() == [f] && edge::is_seam(k, b, x)? {
                found = Some(x);
                break;
            }
        }
        let Some(se) = found else {
            return Ok(false);
        };
        (se, f, vec![f])
    } else {
        return Ok(false);
    };

    let Some(seam_surface) = b.face(seam_f)?.surface.as_ref() else {
        return Ok(false);
    };
    let SurfaceKind::Cone(cyl) = seam_surface.kind() else {
        return Ok(false);
    };
    if !cyl.is_cylinder() {
        return Ok(false);
    }
    let cyl_axis = cyl.rev().position().z_axis();
    let Some(other_f) = edge::faces(b, e, None)?
        .into_iter()
        .find(|f| !exclude_faces.contains(f))
    else {
        return Ok(false);
    };
    let Some(far) = far_end(b, seam_e, at)? else {
        return Ok(false);
    };
    let p0 = vertex::point(b, at)?;
    let p1 = vertex::point(b, far)?;
    let seg = p1 - p0;
    let length = seg.length();
    if !(length.is_finite() && length > b.tolerance()) {
        return Ok(false);
    }
    let Ok(d) = seg.unitize() else {
        return Ok(false);
    };
    if d.cross(cyl_axis).length() > 1e-6 {
        return Ok(false);
    }
    let tol = b.tolerance().max(edge::tolerance(b, seam_e)?);
    // Verify the seam edge is straight along `p0..p1` (not a curved or reversed segment).
    if let Some(curve) = edge::curve(b, seam_e)? {
        if !curve.is_linear(k, tol, false)?.linear {
            return Ok(false);
        }
    }
    let Some(n_f) = face_normal_at(k, b, seam_f, p0, tol)? else {
        return Ok(false);
    };
    let Some(n_g) = face_normal_at(k, b, other_f, p0, tol)? else {
        return Ok(false);
    };
    // Convex edge: ball lies inside the solid (opposite outward normals); concave: outside.
    let sign = if is_concave_edge(k, b, e)? { 1.0 } else { -1.0 };
    let c0 = p0 + n_f * (sign * reach);
    let c1 = p1 + n_f * (sign * reach);
    let Some(other_surface) = b.face(other_f)?.surface.as_ref() else {
        return Ok(false);
    };
    match other_surface.kind() {
        SurfaceKind::Sphere(sphere) => {
            let centre = sphere.base().position().origin();
            let r_s = sphere.radius();
            let outward_sign = if n_g.dot(p0 - centre) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let r_target = r_s + (sign * outward_sign) * reach;
            if !(r_target.is_finite() && r_target > 0.0) {
                return Ok(false);
            }
            let w0 = c0 - centre;
            let w1 = c1 - centre;
            let t_star = (-w0.dot(d)).max(0.0).min(length);
            let d_min = (w0 + d * t_star).length();
            let d_max = w0.length().max(w1.length());
            let eps = gamma(32) * (r_s + reach + length + d_max + 1.0) + tol;
            Ok(r_target + eps < d_min || r_target - eps > d_max)
        }
        SurfaceKind::Plane(plane) => {
            let origin = plane.position().origin();
            let s0 = (c0 - origin).dot(n_g);
            let s1 = (c1 - origin).dot(n_g);
            let s_target = sign * reach;
            let s_min = s0.min(s1);
            let s_max = s0.max(s1);
            let eps = gamma(32) * (reach + length + s0.abs().max(s1.abs()) + 1.0) + tol;
            Ok(s_target + eps < s_min || s_target - eps > s_max)
        }
        SurfaceKind::Cone(cone2) if cone2.is_cylinder() => {
            let pos = cone2.rev().position();
            let origin = pos.origin();
            let axis2 = pos.z_axis();
            let r2 = cone2.radius(0.0);
            let rad0 = (p0 - origin) - axis2 * (p0 - origin).dot(axis2);
            let outward_sign = if n_g.dot(rad0) >= 0.0 { 1.0 } else { -1.0 };
            let r_target = r2 + (sign * outward_sign) * reach;
            if !(r_target.is_finite() && r_target > 0.0) {
                return Ok(false);
            }
            let w0 = c0 - origin;
            let u0 = w0 - axis2 * w0.dot(axis2);
            let ud = d - axis2 * d.dot(axis2);
            let ud_sq = ud.dot(ud);
            let t_star = if ud_sq > 0.0 {
                (-u0.dot(ud) / ud_sq).max(0.0).min(length)
            } else {
                0.0
            };
            let d_min = (u0 + ud * t_star).length();
            let d_max = u0.length().max((u0 + ud * length).length());
            let eps = gamma(32) * (r2 + reach + length + d_max + 1.0) + tol;
            Ok(r_target + eps < d_min || r_target - eps > d_max)
        }
        _ => Ok(false),
    }
}

/// The chain edge `e` continued across its end `at` where the seams of both its faces end
/// together (a mitre between two tubes, both tubes' seams on the mitre's plane): `at`'s other
/// edges are N, between the same two faces as `e` and G1 with it at `at` (within
/// `ang_tol_deg`), and a seam of each of those faces (each with both its sides on it). N;
/// `None` otherwise, for a closed `e` or N, and where one seam alone ends there
/// ([`side_edgeuse_across_seam_vertex`] reads that).
///
/// # Errors
/// Those of the topology walks, the seam test and the tangent test.
fn across_seams(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<EdgeId>> {
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let mut on_e = edge::faces(b, e, None)?;
    on_e.sort();
    let [f, g] = *on_e.as_slice() else {
        return Ok(None);
    };
    let mut next = None;
    // the seams on `f` and on `g`
    let mut seams = [0_usize; 2];
    for x in vertex::edges(b, at, None)? {
        if x == e {
            continue;
        }
        let on = edge::faces(b, x, None)?;
        if let [h] = on.as_slice() {
            if (*h == f || *h == g) && edge::is_seam(k, b, x)? {
                if let Some(s) = seams.get_mut(usize::from(*h == g)) {
                    *s += 1;
                }
                continue;
            }
        }
        if next.is_some() {
            return Ok(None);
        }
        next = Some(x);
    }
    let Some(n) = next else {
        return Ok(None);
    };
    // one seam of each face: two seams of one face are that face's seam running through the
    // vertex, a touch ([`seam_touch`] reads it)
    if seams.contains(&0) || edge::is_closed(b, n)? {
        return Ok(None);
    }
    let mut on_n = edge::faces(b, n, None)?;
    on_n.sort();
    if on_n != on_e {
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
    Ok(g1.then_some(n))
}

/// The end of the chain `edges` that `e` or `n` (two of its pieces, meeting at `at`) reaches:
/// the far vertex of `e`, or else of `n`, that no other chain edge ends at. A seam turned
/// through it stays off the chain, as the chain's arc on the face ends there. `None` where
/// the chain runs on past both (a longer chain, or a closed one).
///
/// # Errors
/// Those of the topology walks.
fn chain_end(
    b: &Brep,
    edges: &[EdgeId],
    e: EdgeId,
    n: EdgeId,
    at: VertexId,
) -> Result<Option<VertexId>> {
    for piece in [e, n] {
        let (s, z) = edge::start_end_vertices(b, piece)?;
        let Some(far) = (if s == Some(at) { z } else { s }) else {
            continue;
        };
        if far == at {
            continue;
        }
        let mut others = 0_usize;
        for &x in edges {
            if x == piece {
                continue;
            }
            let (xs, xz) = edge::start_end_vertices(b, x)?;
            if xs == Some(far) || xz == Some(far) {
                others += 1;
            }
        }
        if others == 0 {
            return Ok(Some(far));
        }
    }
    Ok(None)
}

/// The least sine of the angle between two cylinders' normals at a vertex for them not to touch
/// there (2 degrees, the fillet removal's tangency).
const TOUCH_SINE: f64 = 0.034_899_496_702_500_97;

/// The turns that put both seams of a chain's two cylinders through one end of it, where the
/// chain is a half of a mitre between two tubes: every edge of `edges` lies between the same two
/// cylinder faces, they make one open run (no vertex of three of them), and at both its ends the
/// cylinders touch (their normals within [`TOUCH_SINE`] of one line), as two tubes are tangent
/// where the mitre's ellipse turns over. Where a seam of either face touches the run (ends at
/// one of its vertices), each face whose seam does not already end at the chosen end is turned
/// through it ([`cylinder_seam_through`]): the end a seam already ends at, else the run's first.
/// Both seams then end at a vertex where the run ends anyway: they split no edge of the run, nor
/// of the other half of the mitre (which ends there too), so either half is one edge, blended as
/// one face, before and after the other half is. A face without a seam (a cylinder split into
/// pieces) is not turned. The vertices inside the run where only two of its pieces meet (a
/// boolean's tool left them) are joined too ([`join_split_ends`]). `None` where the chain is
/// not such a run, or nothing touches it.
///
/// # Errors
/// Those of the topology walks and the seam test.
fn tip_turns(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<Option<Tips>> {
    let Some(&first) = edges.first() else {
        return Ok(None);
    };
    let mut pair = edge::faces(b, first, None)?;
    pair.sort();
    let [f, g] = *pair.as_slice() else {
        return Ok(None);
    };
    for &e in edges {
        let mut on = edge::faces(b, e, None)?;
        on.sort();
        if on != pair || edge::is_closed(b, e)? {
            return Ok(None);
        }
    }
    let axis = |x: FaceId| -> Result<Option<(Point3, Vec3)>> {
        Ok(match b.face(x)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Cone(c)) if c.is_cylinder() => {
                let p = *c.rev().position();
                Some((p.origin(), p.z_axis()))
            }
            _ => None,
        })
    };
    let (Some(af), Some(ag)) = (axis(f)?, axis(g)?) else {
        return Ok(None);
    };
    // each vertex of the run and how many of its edges end there
    let mut count: Vec<(VertexId, usize)> = Vec::new();
    for &e in edges {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            match count.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => count.push((v, 1)),
            }
        }
    }
    if count.iter().any(|&(_, n)| n > 2) {
        return Ok(None);
    }
    let ends: Vec<VertexId> = count
        .iter()
        .filter(|&&(_, n)| n == 1)
        .map(|&(v, _)| v)
        .collect();
    let [ta, tb] = *ends.as_slice() else {
        return Ok(None);
    };
    let radial = |(o, d): (Point3, Vec3), p: Point3| {
        let w = p - o;
        (w - d * w.dot(d)).unitize().ok()
    };
    let mut touch = true;
    for v in [ta, tb] {
        let p = vertex::point(b, v)?;
        touch &= match (radial(af, p), radial(ag, p)) {
            (Some(x), Some(y)) => x.cross(y).length() <= TOUCH_SINE,
            _ => false,
        };
    }
    if !touch {
        return Ok(None);
    }
    // where each face's seam ends
    let mut seam_ends = Vec::new();
    for x in [f, g] {
        let mut at: Vec<VertexId> = Vec::new();
        for e in crate::topology::face::p4::edges(b, x, None, false, None)? {
            if edge::faces(b, e, None)?.as_slice() == [x] && edge::is_seam(k, b, e)? {
                let (s, z) = edge::start_end_vertices(b, e)?;
                at.extend([s, z].into_iter().flatten());
            }
        }
        seam_ends.push((x, at));
    }
    let on_run = |v: &VertexId| count.iter().any(|(w, _)| w == v);
    // the vertices inside the half where nothing but two of its pieces meet
    let mut joins = Vec::new();
    for &(v, n) in &count {
        if n == 2 && vertex::edges(b, v, None)?.len() == 2 {
            joins.push(v);
        }
    }
    let touched = seam_ends.iter().any(|(_, at)| at.iter().any(on_run));
    if !touched && joins.is_empty() {
        return Ok(None);
    }
    let target = [ta, tb]
        .into_iter()
        .find(|t| seam_ends.iter().any(|(_, at)| at.contains(t)))
        .unwrap_or(ta);
    let p = vertex::point(b, target)?;
    let turns = if touched {
        seam_ends
            .into_iter()
            .filter(|(_, at)| !at.is_empty() && !at.contains(&target))
            .map(|(x, _)| (x, p))
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(Tips {
        faces: [f, g],
        turns,
        joins,
    }))
}

/// What [`tip_turns`] plans for a half of a mitre.
struct Tips {
    /// The half's two faces.
    faces: [FaceId; 2],
    /// Each face whose seam is turned, with the end it is turned through.
    turns: Vec<(FaceId, Point3)>,
    /// The vertices inside the half where only two of its pieces meet.
    joins: Vec<VertexId>,
}

/// Whether `s` is a cylinder: a cone of no angle.
fn is_cylinder(s: &Surface) -> bool {
    matches!(s.kind(), SurfaceKind::Cone(c) if c.is_cylinder())
}

/// A point of face `f`'s seam: an end of an edge with the face on both its sides. `None` for a
/// face without a seam.
///
/// # Errors
/// Those of the topology walks and the seam test.
fn seam_point(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Point3>> {
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
            let (s, _) = edge::start_end_vertices(b, e)?;
            if let Some(v) = s {
                return Ok(Some(vertex::point(b, v)?));
            }
        }
    }
    Ok(None)
}

/// `surface`, a cylinder whose seam runs through `seam`, turned about its axis so that its seam
/// runs through `p`: by the angle about the axis from `seam` to `p`, whatever angle its
/// parameterisation starts its seam at ([`turned_by`]). `None` for another surface, or a point
/// on the axis.
///
/// # Errors
/// Those of placing the surface.
fn cylinder_seam_through(
    k: &Kernel,
    surface: &Surface,
    seam: Point3,
    p: Point3,
) -> Result<Option<Surface>> {
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    if !c.is_cylinder() {
        return Ok(None);
    }
    let position = *c.rev().position();
    let (Some(from), Some(to)) = (angle_about(&position, seam), angle_about(&position, p)) else {
        return Ok(None);
    };
    Ok(Some(turned_by(k, surface, &position, to - from)?))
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
/// Those of reading the split ([`split_across`]), the topology walks and the tangent test.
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
        let Some(split) = split_across(k, b, x)? else {
            continue;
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

/// Edge `e` continued across its end `at` where nothing but the curve's own start splits it: N,
/// the only other edge at `at`, between the same two faces, G1 there (within `ang_tol_deg`). A
/// boolean starts a closed intersection curve at a point of the curve's own placement and leaves
/// a vertex there when another edge cuts the curve elsewhere (a ball's rim on a plate starts at
/// its +Y point, solidcraft#32240). `None` otherwise, for a closed edge, and where the two make a
/// whole closed curve (one of their vertices has to stay).
///
/// # Errors
/// Those of the topology walks and the tangent test.
fn across_split_point(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<EdgeId>> {
    let n = match *vertex::edges(b, at, None)?.as_slice() {
        [x, n] if x == e => n,
        [n, x] if x == e => n,
        _ => return Ok(None),
    };
    let (Some(p), Some(q)) = (far_end(b, e, at)?, far_end(b, n, at)?) else {
        return Ok(None);
    };
    if n == e || p == q {
        return Ok(None);
    }
    let (mut on_e, mut on_n) = (edge::faces(b, e, None)?, edge::faces(b, n, None)?);
    on_e.sort();
    on_n.sort();
    if on_e.len() != 2 || on_e != on_n {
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
    Ok(g1.then_some(n))
}

/// Whether the blend's cross-section at the end `at` of chain edge `e`, the plane through `at`
/// across `e`, is cut within `reach` of `at` by another edge of `e`'s faces, not of the chain
/// `edges` and not ending at `at` (the seam): a bore that cuts a ball's rim 0.81 past `at` and
/// comes back over that plane 1.127 from it. The blend then ends on that edge past `at`, on the
/// next piece of the rim, which the solver of `e`'s piece does not reach.
///
/// # Errors
/// Those of the topology walks; a cancellation of the crossings (an edge without any other
/// answer is not counted as cutting).
fn section_cut(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<bool> {
    let Some(across) = leaving(k, b, e, at)? else {
        return Ok(false);
    };
    let p = vertex::point(b, at)?;
    for f in edge::faces(b, e, None)? {
        for x in crate::topology::face::p4::edges(b, f, None, false, None)? {
            let (s, z) = edge::start_end_vertices(b, x)?;
            if edges.contains(&x) || s == Some(at) || z == Some(at) {
                continue;
            }
            let crossings = match edge_plane_crossings(k, b, x, p, across) {
                Ok(found) => found,
                Err(c) if c.is_cancelled() => return Err(c),
                Err(_) => continue,
            };
            for crossing in crossings {
                let ends = match crossing {
                    PlaneCrossing::Point(on) => [on, on],
                    PlaneCrossing::Along { start, end } => [start, end],
                };
                if ends.iter().any(|on| on.point.distance(p) <= reach) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether edges `e` and `n`, joined at `at`, would be one edge whose blend's two ends may run
/// into each other: their other ends, neither a split point, no farther apart than twice the
/// blend's `reach`. A blend round a ball's rim so wide that its foot on the ball passes behind
/// the form that cuts the rim closes there.
///
/// # Errors
/// Those of the topology walks.
fn ends_meet(b: &Brep, e: EdgeId, n: EdgeId, at: VertexId, reach: f64) -> Result<bool> {
    let (Some(p), Some(q)) = (far_end(b, e, at)?, far_end(b, n, at)?) else {
        return Ok(true);
    };
    for v in [p, q] {
        if vertex::edges(b, v, None)?.len() == 2 {
            return Ok(false);
        }
    }
    Ok(vertex::point(b, p)?.distance(vertex::point(b, q)?) <= 2.0 * reach)
}

/// The end of edge `e` that is not `at`; `None` for a closed edge or one without both ends.
///
/// # Errors
/// Those of the topology walk.
fn far_end(b: &Brep, e: EdgeId, at: VertexId) -> Result<Option<VertexId>> {
    Ok(match edge::start_end_vertices(b, e)? {
        (Some(s), Some(z)) if s != z => Some(if s == at { z } else { s }),
        _ => None,
    })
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
        match seam_split(k, b, x, &[]) {
            Ok(Some(split)) => Ok(Some(split)),
            Ok(None) => wrapping_split(k, b, x),
            Err(err) => Err(err),
        }
    };
    match read {
        Ok(split) => Ok(split),
        Err(c) if c.is_cancelled() => Err(c),
        Err(_) => Ok(None),
    }
}

/// Whether a face of edge `e` is a ball's.
///
/// # Errors
/// Those of the topology walks.
fn on_ball(b: &Brep, e: EdgeId) -> Result<bool> {
    for f in edge::faces(b, e, None)? {
        let kind = b.face(f)?.surface.as_ref().map(Surface::kind);
        if matches!(kind, Some(SurfaceKind::Sphere(_))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Edge `x` as a seam split [`seam_split`] does not read ([`wrapping_cone_seam_split`]), its seam
/// put where the joined face's boundary, every edge of the two faces but `x`, leaves room:
/// - in the middle of the widest gap that boundary leaves round the axis, where it leaves one.
///   [`seam_split`] wants `x` itself enclosed too, and a seam laid on the surface when two faces
///   were merged has no B-spline to enclose it by. A hole open at a plate's side has such a gap;
///   a seam anywhere else splits its rim in two (solidcraft#32169);
/// - in the widest gap between the faces' vertices, where the boundary goes all the way round
///   (solidcraft#31044).
///
/// `None` where the two go all the way round and meet again at a vertex off `x` (a
/// countersink's, whose bottom circle touches the plate's side): joined, the face would touch
/// itself there (solidcraft#32170).
///
/// # Errors
/// Those of [`wrapping_cone_seam_split`], of the topology walks and of [`analytic_seam_in_gap`].
fn wrapping_split(k: &Kernel, b: &mut Brep, x: EdgeId) -> Result<Option<SeamSplit>> {
    let Some(mut split) = wrapping_cone_seam_split(k, b, x)? else {
        return Ok(None);
    };
    let [f, g] = split.faces;
    let mut boundary = crate::topology::face::p4::edges(b, f, None, false, None)?;
    boundary.extend(crate::topology::face::p4::edges(b, g, None, false, None)?);
    boundary.retain(|&e| e != x);
    let gap = analytic_seam_in_gap(k, b, f, &boundary, b.tolerance())?;
    if let Some((_, middle, _)) = gap.filter(|&(_, _, width)| is_wide_gap(k, width)) {
        let SurfaceKind::Cone(cone) = split.was.kind() else {
            return Ok(None);
        };
        // the gap's middle is an angle from the X axis; the seam, which `x`'s ends lie on, need
        // not be there (a wall merged from a STEP file's quarters starts its turn at any of them)
        let position = *cone.rev().position();
        let [end, _] = split.ends;
        let Some(seam) = angle_about(&position, vertex::point(b, end)?) else {
            return Ok(None);
        };
        split.turned = turned_by(k, &split.was, &position, middle.to_radians() - seam)?;
        return Ok(Some(split));
    }
    for e in boundary {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            let on = vertex::faces(b, v)?;
            if !split.ends.contains(&v) && on.contains(&f) && on.contains(&g) {
                return Ok(None);
            }
        }
    }
    Ok(Some(split))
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

std::thread_local! {
    /// [`with_swept_walls`] is running on this thread.
    static SWEPT_WALLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`with_swept_walls`] is running on this thread.
#[must_use]
pub fn swept_walls() -> bool {
    SWEPT_WALLS.with(std::cell::Cell::get)
}

/// `f`, with the chains it blends on this thread taken across the split of a wall whose two faces
/// each have their own part of the turn ([`swept_ruling_split`], #32012): for a blend that was
/// refused with the wall left in two. A file's reader leaves such walls, and the quarter rounds
/// of a tongue as thick as they are wide are the same to look at, and blend as they are.
pub fn with_swept_walls<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            SWEPT_WALLS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(SWEPT_WALLS.with(|c| c.replace(true)));
    f()
}

/// What is done with the seams that only the rules of solidcraft#35655 move off a chain, per
/// thread: one whose own edge runs acutely beside a piece of the chain at its vertex
/// ([`within_seam_end_reach`]), and a cone's or a torus's where a turn before joined pieces of
/// the chain on it ([`chain_off_short_seam_pieces`]; without that rule the turn fails there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeamTurns {
    /// They are moved.
    Moved,
    /// As [`SeamTurns::Moved`]; `true` once one was.
    Watched(bool),
    /// They stay where they are.
    Left,
}

std::thread_local! {
    /// This thread's [`SeamTurns`] ([`with_seam_turns`]).
    static SEAM_TURNS: std::cell::Cell<SeamTurns> =
        const { std::cell::Cell::new(SeamTurns::Moved) };
}

/// This thread's [`SeamTurns`].
#[must_use]
pub fn seam_turns() -> SeamTurns {
    SEAM_TURNS.with(std::cell::Cell::get)
}

/// Whether a seam that only the rules of [`SeamTurns`] move is moved, noting it where they are
/// watched.
fn turns_seam() -> bool {
    match seam_turns() {
        SeamTurns::Left => return false,
        SeamTurns::Watched(_) => SEAM_TURNS.with(|c| c.set(SeamTurns::Watched(true))),
        SeamTurns::Moved => {}
    }
    true
}

/// `f` with this thread's [`SeamTurns`] `how`, put back as it was afterwards, and what `f`
/// left it.
pub fn with_seam_turns<T>(how: SeamTurns, f: impl FnOnce() -> T) -> (T, SeamTurns) {
    struct Restore(SeamTurns);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            SEAM_TURNS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(SEAM_TURNS.with(|c| c.replace(how)));
    let made = f();
    let left = seam_turns();
    (made, left)
}

/// What is done with the seams a chamfer that was refused is built once more without
/// ([`with_seams_cleared`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClearSeams {
    /// Left where they are.
    Off,
    /// Left where they are ([`watching_seams_to_clear`]); `true` once one was seen.
    Watching(bool),
    /// Taken off the chain.
    Cleared,
}

std::thread_local! {
    static CLEAR_SEAMS: std::cell::Cell<ClearSeams> = const { std::cell::Cell::new(ClearSeams::Off) };
}

/// Whether [`with_seams_cleared`] is running on this thread.
fn seams_cleared() -> bool {
    CLEAR_SEAMS.with(std::cell::Cell::get) == ClearSeams::Cleared
}

/// Whether [`watching_seams_to_clear`] is running on this thread and has seen none yet.
fn watching_seams() -> bool {
    CLEAR_SEAMS.with(std::cell::Cell::get) == ClearSeams::Watching(false)
}

/// Notes for [`watching_seams_to_clear`] a seam that [`with_seams_cleared`] would clear.
fn note_seam_to_clear() {
    if watching_seams() {
        CLEAR_SEAMS.with(|c| c.set(ClearSeams::Watching(true)));
    }
}

/// `f` with [`CLEAR_SEAMS`] at `state`, and whether a seam was noted meanwhile. What `f` noted
/// is noted for a watch this runs within too.
fn clearing_seams<T>(state: ClearSeams, f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(ClearSeams);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            let noted = CLEAR_SEAMS.with(|c| c.replace(before)) == ClearSeams::Watching(true);
            if noted {
                note_seam_to_clear();
            }
        }
    }
    let _restore = Restore(CLEAR_SEAMS.with(|c| c.replace(state)));
    let made = f();
    let noted = CLEAR_SEAMS.with(std::cell::Cell::get) == ClearSeams::Watching(true);
    (made, noted)
}

/// `f`, with the chains it blends on this thread taken off a cylinder's or cone's seam that
/// splits them or lies under their ends, however long the pieces (module docs, "A chamfer that
/// does not hold its setback across a seam").
pub fn with_seams_cleared<T>(f: impl FnOnce() -> T) -> T {
    clearing_seams(ClearSeams::Cleared, f).0
}

/// `f`, and whether the chains it blends on this thread have a seam [`with_seams_cleared`] would
/// take them off. Where they have none, `f` run again so does the same work to the same end.
pub fn watching_seams_to_clear<T>(f: impl FnOnce() -> T) -> (T, bool) {
    clearing_seams(ClearSeams::Watching(false), f)
}

/// What is done with the balls beside a chain whose axis is not square to it ([`poles_off_rim`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BallPoles {
    /// Left as they are.
    Left,
    /// Left as they are ([`watching_poles`]); `true` once one was seen.
    Watching(bool),
    /// Placed with their poles off the chain ([`with_poles_off`]).
    Off,
}

/// Whether the balls beside a chain are placed with their poles off it; under [`watching_poles`]
/// it is noted that there is one.
fn poles_taken() -> bool {
    let state = second_tries().poles;
    if matches!(state, BallPoles::Watching(_)) {
        set_poles(BallPoles::Watching(true));
    }
    state == BallPoles::Off
}

/// Whether [`watching_poles`] or [`with_poles_off`] is running on this thread.
#[must_use]
pub fn poles_asked() -> bool {
    second_tries().poles != BallPoles::Left
}

/// `f` with [`SecondTries::poles`] at `state`, and the state it leaves.
fn poles_at<T>(state: BallPoles, f: impl FnOnce() -> T) -> (T, BallPoles) {
    struct Restore(BallPoles);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            set_poles(before);
        }
    }
    let _restore = Restore(set_poles(state));
    let made = f();
    (made, second_tries().poles)
}

/// `f`, and whether a chain it blends on this thread runs beside a ball that [`with_poles_off`]
/// would place another way. Where none does, `f` run again so does the same work to the same end.
pub fn watching_poles<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let (made, left) = poles_at(BallPoles::Watching(false), f);
    (made, left == BallPoles::Watching(true))
}

/// `f`, with the balls beside the chains it blends on this thread placed with their poles off
/// them (module docs, "A ball's poles"): only for a blend refused with them left, as the seam of
/// a ball placed so may cut the chain where the one it had did not.
pub fn with_poles_off<T>(f: impl FnOnce() -> T) -> T {
    poles_at(BallPoles::Off, f).0
}

/// What a chain is asked of a seam that lies inside its blend's band ([`seam_inside_band`]) or
/// stands on a corner of the chain ([`seam_at_corner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BandSeams {
    /// Outside [`with_band_seams`]: left where it is.
    Off,
    /// Left where it is; `true` once one was seen.
    Watching(bool),
    /// Taken off the chain, the pieces joined.
    Taken,
}

/// The second tries of a refused blend running on this thread: with the seams inside its band
/// taken off the chain ([`with_band_seams`]), and with the balls' poles off it
/// ([`with_poles_off`]).
#[derive(Clone, Copy, Debug)]
struct SecondTries {
    band: BandSeams,
    poles: BallPoles,
}

std::thread_local! {
    static SECOND_TRIES: std::cell::Cell<SecondTries> = const {
        std::cell::Cell::new(SecondTries { band: BandSeams::Off, poles: BallPoles::Left })
    };
}

fn second_tries() -> SecondTries {
    SECOND_TRIES.with(std::cell::Cell::get)
}

/// Sets [`SecondTries::band`], and answers what it was.
fn set_band(band: BandSeams) -> BandSeams {
    let before = second_tries();
    SECOND_TRIES.with(|c| c.set(SecondTries { band, ..before }));
    before.band
}

/// Sets [`SecondTries::poles`], and answers what it was.
fn set_poles(poles: BallPoles) -> BallPoles {
    let before = second_tries();
    SECOND_TRIES.with(|c| c.set(SecondTries { poles, ..before }));
    before.poles
}

/// Whether [`with_band_seams`] is running on this thread.
#[must_use]
pub fn band_seams_asked() -> bool {
    second_tries().band != BandSeams::Off
}

/// `f`, with the seams that lie inside the band of the chains it blends on this thread
/// ([`seam_inside_band`], solidcraft#34107) or stand on a corner of them ([`seam_at_corner`],
/// solidcraft#41015) taken off the chain where `take`, else left where they are; and whether one
/// was left so.
///
/// That a contact line passes such a seam by does not say that the Join at it fails: the contact
/// may have rolled on past the seam's far end, onto the round over a pocket's rim. The pieces on
/// both sides build there, and the one edge they join into may not. So the seam is taken only for
/// a blend that was refused with it left.
pub fn with_band_seams<T>(take: bool, f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(BandSeams);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            set_band(before);
        }
    }
    let state = if take {
        BandSeams::Taken
    } else {
        BandSeams::Watching(false)
    };
    let _restore = Restore(set_band(state));
    let made = f();
    let left = second_tries().band == BandSeams::Watching(true);
    (made, left)
}

/// [`split_of`] an edge the chain runs on across, where the two faces may also each have their own
/// part of the turn for a surface ([`swept_ruling_split`], #32012), under [`with_swept_walls`]. Beside the chain such a pair is
/// left: the quarter rounds over and under a wall's middle are one, and a blend that ends on them
/// is built on each.
///
/// # Errors
/// A cancellation of [`split_of`]; those of [`swept_ruling_split`].
fn split_across(k: &Kernel, b: &mut Brep, x: EdgeId) -> Result<Option<SeamSplit>> {
    if let Some(split) = split_of(k, b, x)? {
        return Ok(Some(split));
    }
    if !swept_walls() {
        return Ok(None);
    }
    swept_ruling_split(k, b, x)
}

/// Not upstream (solidcraft#20980): the seam splits beside chain edge `e` at its end `at`: for
/// each other edge S at `at` not of the chain `edges`, whose other end the blend reaches (no
/// farther from `e` than `reach`), each seam
/// split X ([`split_of`]) at S's other end whose faces include a face of both `e` and S, the
/// face the blend rolls on, which X narrows to a strip as wide as S. Joined, the strip is the
/// face again and S runs on to the next edge, so the blend's rails end on it.
/// - Where the chain runs on through `at` into another of its edges (a corner of the chain):
///   every such split.
/// - At an end of the chain: only a split that runs from S's far end up to the chain
///   (solidcraft#26811). The chain, S and X then close the face off as a wedge with its tip
///   on the chain, and a rail that passes S's far end has no edge of the wedge to end on.
///   Also a split of the face the round ends on (S's face that is not `e`'s), wherever it
///   runs: the rail runs on along that face past S (solidcraft#21939).
///   Any other split there is left: the round ends on, or rolls over, the faces past it
///   (solidcraft#17345).
///
/// Where S's other end only splits its curve ([`across_split_point`]), or a split found there
/// does ([`across_seam_split`]), the same is asked of the curve's next piece at its other end.
/// The second list is the split points so passed.
///
/// What the blend reaches is told from the distance, not from S's length: a blend 2 wide round a
/// bore passes a point of a slanted rim 1.81 from the bore, 2.36 along that rim
/// (solidcraft#32239).
///
/// # Errors
/// Those of the topology walks, the closest point, the length enclosure and of reading a split.
fn splits_beside(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<(Vec<SeamSplit>, Vec<VertexId>)> {
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut found = Vec::new();
    let mut points = Vec::new();
    let through = vertex::edges(b, at, None)?;
    let corner = through.iter().any(|&x| x != e && edges.contains(&x));
    let on_e = edge::faces(b, e, None)?;
    for first in through {
        let (mut side, mut near) = (first, at);
        for _ in 0..SIDE_EDGE_CHAIN_STEPS {
            if edges.contains(&side) {
                break;
            }
            let Some(far) = far_end(b, side, near)? else {
                break;
            };
            let on_side = edge::faces(b, side, None)?;
            if let Some(next) = across_split_point(k, b, side, far, tol_deg)? {
                if edges.contains(&next)
                    || !on_side.iter().any(|f| on_e.contains(f))
                    || !reaches(k, b, (e, at), far, side, reach)?
                {
                    break;
                }
                points.push(far);
                (side, near) = (next, far);
                continue;
            }
            let mut beside = Vec::new();
            for x in vertex::edges(b, far, None)? {
                if x == side || edges.contains(&x) || !on_cones_or_spheres(b, x)? {
                    continue;
                }
                let on_x = edge::faces(b, x, None)?;
                let narrows = on_x.iter().any(|f| on_e.contains(f) && on_side.contains(f));
                // at an end of the chain, a split of the face the round ends on, S's face that is
                // not `e`'s: the round's end runs on along that face past S (solidcraft#21939)
                let ends_on = !corner
                    && on_x
                        .iter()
                        .any(|f| !on_e.contains(f) && on_side.contains(f));
                if !(narrows || ends_on) {
                    continue;
                }
                let Some(split) = split_of(k, b, x)? else {
                    continue;
                };
                // at an end of the chain, only a split that runs up to the chain, or one of the
                // face the round ends on
                let mut to_chain = corner || ends_on;
                for &v in &split.ends {
                    if to_chain {
                        break;
                    }
                    to_chain =
                        v != far && vertex::edges(b, v, None)?.iter().any(|y| edges.contains(y));
                }
                if to_chain {
                    beside.push(split);
                }
            }
            if beside.is_empty() || !reaches(k, b, (e, at), far, side, reach)? {
                break;
            }
            found.extend(beside);
            let Some((next, _)) = across_seam_split(k, b, side, far, tol_deg)? else {
                break;
            };
            (side, near) = (next, far);
        }
    }
    Ok((found, points))
}

/// Whether a blend of edge `e` that reaches `reach` from it reaches vertex `v`, the far end of
/// the side edge `side` at `e`'s end `at` or of a piece of it further on: `v` no farther than
/// `reach` from `e`, or from the way `e` runs on past `at` (round its circle, or along its tangent
/// where its curve does not go round), as the blend's rails run on there; or `side` proved no
/// longer than `reach`.
///
/// # Errors
/// Those of the closest point, the curve evaluation and the length enclosure.
fn reaches(
    k: &Kernel,
    b: &Brep,
    (e, at): (EdgeId, VertexId),
    v: VertexId,
    side: EdgeId,
    reach: f64,
) -> Result<bool> {
    if let Some(curve) = edge::curve(b, e)? {
        let p = vertex::point(b, v)?;
        let whole = curve.natural_interval();
        let (first, last) = (
            curve.evaluate_point(k, whole.min())?,
            curve.evaluate_point(k, whole.max())?,
        );
        let round = first.distance(last) <= b.edge(e)?.tolerance;
        let on = if round { whole } else { b.edge(e)?.interval };
        let foot =
            curve.drop_point(k, &on, p, None, BIG_DOUBLE, None, SolverOperation::Minimize)?;
        if foot.success && curve.evaluate_point(k, foot.parameter)?.distance(p) <= reach {
            return Ok(true);
        }
        if !round {
            if let Some(t) = leaving(k, b, e, at)? {
                let w = p - vertex::point(b, at)?;
                if w.dot(t) <= 0.0 && (w - t * w.dot(t)).length() <= reach {
                    return Ok(true);
                }
            }
        }
    }
    no_longer_than(k, b, side, reach)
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

/// Whether piece `piece` of the chain `edges`, one end at the seam's vertex `at`, is proved no
/// longer than the blend reaches along it from its other end: `reach` (how far the blend
/// reaches from its edge at a right wedge) times the factor of the chain's corner there
/// ([`corner_reach_factor`]). A piece within that reach has the corner's blend run on past the
/// seam, which the piece's solver does not reach (solidcraft#30374).
///
/// A piece whose other end is a cusp with another edge of the chain on a face of both (the two
/// leave that vertex within the kernel's angular tolerance of one direction, [`ends_in_cusp`]) is
/// within reach whatever its length: the face between them narrows to nothing, and the two
/// blends cross only where it is as wide as both bands, R acos((R - d) / (R + d)) from the
/// tangent point for a line into an arc of radius R, a distance no multiple of the size bounds
/// (solidcraft#36264). The corner factor leaves a cusp out (the blend corner's Roll-over
/// takes it), so it is read here.
///
/// # Errors
/// Those of the topology walks, the curve evaluation and the length enclosure.
fn within_corner_reach(
    k: &Kernel,
    b: &Brep,
    piece: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<bool> {
    if ends_in_cusp(k, b, piece, at, edges, k.tolerances.ang_tol_deg)? {
        return Ok(true);
    }
    let (s, z) = edge::start_end_vertices(b, piece)?;
    let far = if s == Some(at) { z } else { s };
    let factor = match far {
        Some(far) if far != at => {
            corner_reach_factor(k, b, piece, far, edges, k.tolerances.ang_tol_deg)?
        }
        _ => 1.0,
    };
    no_longer_than(k, b, piece, reach * factor)
}

/// Whether edge `e`, one end at `at`, meets an edge of the chain `edges` at its other end in a
/// cusp: that edge, on a face of `e`'s, leaves the vertex along `e` within `ang_tol_deg`
/// ([`corner_reach_factor`]'s cusp). An edge whose tangent there cannot be evaluated is none.
///
/// # Errors
/// Those of the topology walks and an evaluation's cancellation.
fn ends_in_cusp(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    edges: &[EdgeId],
    ang_tol_deg: f64,
) -> Result<bool> {
    let Some(v) = far_end(b, e, at)? else {
        return Ok(false);
    };
    let cusp = det::cos(ang_tol_deg.to_radians());
    let Some(te) = leaving(k, b, e, v)? else {
        return Ok(false);
    };
    let on_e = edge::faces(b, e, None)?;
    for x in vertex::edges(b, v, None)? {
        if x == e || !edges.contains(&x) {
            continue;
        }
        if !edge::faces(b, x, None)?.iter().any(|f| on_e.contains(f)) {
            continue;
        }
        if leaving(k, b, x, v)?.is_some_and(|tx| te.dot(tx) >= cusp) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether one of the two `pieces` of the chain `edges` at the seam's vertex `at` is proved no
/// longer than the blend reaches along it from there: [`within_corner_reach`] with the factor of
/// the seam's own edge running acutely beside the piece (a revolved face's generator meeting the
/// chain where it crosses the seam), counted as a side edge at the far end is
/// (solidcraft#35655). Asked last, of a chain no other rule finds short there, so that
/// [`with_seam_turns`] learns of the seams this rule alone moves. Under
/// [`SeamTurns::Left`], `false`.
///
/// # Errors
/// Those of [`within_corner_reach`].
fn within_seam_end_reach(
    k: &Kernel,
    b: &Brep,
    pieces: [EdgeId; 2],
    at: VertexId,
    edges: &[EdgeId],
    reach: f64,
) -> Result<bool> {
    if seam_turns() == SeamTurns::Left {
        return Ok(false);
    }
    for piece in pieces {
        let factor = corner_reach_factor(k, b, piece, at, edges, k.tolerances.ang_tol_deg)?;
        if no_longer_than(k, b, piece, reach * factor)? {
            return Ok(turns_seam());
        }
    }
    Ok(false)
}

/// How far, in sizes, a blend reaches along edge `e` of the chain `edges` from its end `v`: the
/// most, at least 1, over each other edge X at `v` that shares a face with `e`:
/// - for another edge X of the chain (a corner of the chain), cot(a / 2), where a is the angle at
///   `v` between `e` and X leaving it: a ball of radius r against the two walls sits on the
///   bisector and touches each edge r cot(a / 2) from `v` (solidcraft#30374);
/// - for an unblended side edge X on a shared face (a rim or end edge meeting `e` at an acute
///   angle a < 45°), cot(a): a rail at offset r from `e` crosses X at r cot(a) from `v`
///   (solidcraft#31695).
///
/// An edge that leaves `v` along `e` within `ang_tol_deg` (a cusp: a line running tangentially
/// into an arc, the face between them narrowing to nothing, solidcraft#22151) makes no wedge for
/// the ball, and the blend corner's Roll-over takes it; it adds nothing, nor does an edge whose
/// tangent there cannot be evaluated. The factor is therefore at most cot(`ang_tol_deg` / 2).
///
/// # Errors
/// Those of the topology walks and an evaluation's cancellation.
fn corner_reach_factor(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    edges: &[EdgeId],
    ang_tol_deg: f64,
) -> Result<f64> {
    // the cosine of the angle within which two edges leaving `v` are a cusp
    let cusp = det::cos(ang_tol_deg.to_radians());
    let Some(te) = leaving(k, b, e, v)? else {
        return Ok(1.0);
    };
    let on_e = edge::faces(b, e, None)?;
    let mut factor: f64 = 1.0;
    for x in vertex::edges(b, v, None)? {
        if x == e || !edge::faces(b, x, None)?.iter().any(|f| on_e.contains(f)) {
            continue;
        }
        let Some(tx) = leaving(k, b, x, v)? else {
            continue;
        };
        // cot(a / 2) = sqrt((1 + cos a) / (1 - cos a)) for a blended corner edge,
        // cot(a) = cos a / sqrt(1 - cos^2 a) for an unblended acute side edge.
        let c = te.dot(tx).clamp(-1.0, 1.0);
        if c <= 0.0 || c >= cusp {
            // a right angle or wider: the ball reaches r or less along the piece; or a cusp
            continue;
        }
        let reach_scale = if edges.contains(&x) {
            ((1.0 + c) / (1.0 - c)).sqrt()
        } else {
            c / (1.0 - c * c).sqrt()
        };
        factor = factor.max(reach_scale);
    }
    Ok(factor)
}

/// The unit tangent of edge `e` leaving its end `v` (into the edge); `None` for an edge
/// without a curve, an evaluation that fails, or a tangent of zero length. A closed edge leaves
/// `v` from its start.
///
/// # Errors
/// Those of the topology walks; the evaluation's that [`ignored`] passes on (a cancellation,
/// `Unported`, out of fuel, not certified).
fn leaving(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let from_start = edge::start_vertex(b, e)? == Some(v);
    let t = if from_start {
        interval.min()
    } else {
        interval.max()
    };
    let pv = ignored(curve.evaluate(k, t, 1, true, true).map(Some), None)?;
    let Some([_, d, ..]) = pv.as_deref() else {
        return Ok(None);
    };
    let d = *d;
    let d = if from_start { d } else { -d };
    Ok(d.unitize().ok())
}

/// The surface of face `f`, a ball, turned about its axis so that its seam meets the chain
/// `edges` in the middle of its longest edge on `f`, as far from that edge's ends as it can be.
/// Not into the gap the chain leaves, as a cone's: the chain round a ball's rim would be one edge
/// then, and a blend so wide that its foot passes behind the form that cuts the rim has its two
/// ends run into each other, which are trimmed against each other where they are ends of two
/// edges and not where they are the two ends of one ([`ends_meet`]). `None` where the ball does not
/// go all the way round or the chain has no edge on `f` off its axis.
///
/// # Errors
/// Those of the topology walks, the curve evaluation and of placing the surface.
fn ball_turned_mid_chain(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
) -> Result<Option<Surface>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(ball) = surface.kind() else {
        return Ok(None);
    };
    let domain = ball.base.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    let mut longest: Option<(f64, EdgeId)> = None;
    for &e in edges {
        if !edge::faces(b, e, None)?.contains(&f) {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let length = curve
            .approximate_length(k, &b.edge(e)?.interval, 5, false)?
            .0;
        if longest.is_none_or(|(most, _)| length > most) {
            longest = Some((length, e));
        }
    }
    let Some((_, e)) = longest else {
        return Ok(None);
    };
    let position = *ball.base.position();
    let Some(angle) = middle(k, b, e)?.and_then(|p| angle_about(&position, p)) else {
        return Ok(None);
    };
    Ok(Some(turned_by(
        k,
        surface,
        &position,
        angle - domain.min().to_radians(),
    )?))
}

/// Whether the middle of a gap `width` degrees wide about the axis of `surface` (a cone or a
/// torus), between the edges `arcs` of a chain on it, is farther than the tolerance from every
/// end of theirs. Arcs that meet end to end can leave a gap of 1e-12 degrees by the rounding of
/// their windows (solidcraft#40887): a seam turned into it would run through the vertex they meet
/// at. A notch a third of a degree wide is a gap (a ring's flat rim, its notch on the seam).
///
/// # Errors
/// Those of reading the arcs' vertices.
fn gap_clears_vertices(b: &Brep, surface: &Surface, arcs: &[EdgeId], width: f64) -> Result<bool> {
    let position = match surface.kind() {
        SurfaceKind::Cone(c) => *c.rev().position(),
        SurfaceKind::Torus(t) => *t.base().position(),
        _ => return Ok(false),
    };
    let half = det::sin((0.5 * width).to_radians().min(std::f64::consts::FRAC_PI_2));
    for &e in arcs {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            let p = vertex::point(b, v)?;
            // (a vertex on the axis is at no angle: every seam runs through it)
            if angle_about(&position, p).is_none() {
                continue;
            }
            let d = p - position.origin();
            let off = det::hypot(d.dot(position.x_axis()), d.dot(position.y_axis()));
            if off * half <= vertex::tolerance(b, v)?.max(b.tolerance()) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The surface of face `f`, a cone or a torus, turned about its axis so that its seam
/// is in the middle of the widest gap the chain's arcs on `f` leave about the axis
/// ([`analytic_seam_in_gap`], the arcs as its boundary, each there and back; closed edges left
/// out). `None` where the chain has no arc on `f` that is not closed.
///
/// Arcs that go all the way round leave no gap, or one of 1e-12 degrees by the rounding of their
/// windows (solidcraft#40887): a seam turned into that would run through the vertex they meet at.
/// So a gap no wider than twice the kernel's angle tolerance, the least [`cone_seam_in_vertex_gap`]
/// takes, comes second on a cone: the seam is put in the widest gap between the vertices on it,
/// where it crosses an arc well away from the arc's ends. On a torus, which has no such answer,
/// it goes into the narrow gap (a notch 0.3 degrees wide in a ring's flat rim), if the gap's
/// middle clears the vertices beside it ([`gap_clears_vertices`]), and stays (`None`) if not.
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
    let gap = analytic_seam_in_gap(k, b, f, &arcs, b.tolerance())?;
    if let Some((turned, _, width)) = &gap {
        if *width > 2.0 * k.tolerances.ang_tol_deg {
            return Ok(Some(turned.clone()));
        }
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    if let Some(turned) = cone_seam_in_vertex_gap(k, b, &[f], &surface)? {
        return Ok(Some(turned));
    }
    match gap {
        Some((turned, _, width)) if gap_clears_vertices(b, &turned, &arcs, width)? => {
            Ok(Some(turned))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_wedge;

    #[test]
    fn corner_reach_factor_scales_acute_unblended_side_edges_by_cot_angle() -> Result<()> {
        let mut kernel = Kernel::default();
        // Triangular prism in XY: base [0, 3] along X, slanted edge (0, 0) -> (3, 1),
        // meeting at origin with angle a = atan(1 / 3) => cot(a) = 3, cot(a / 2) = 3 + sqrt(10).
        let wedge = create_wedge(
            &mut kernel,
            Point3::ZERO,
            [3.0, 1.0, 2.0],
            [3.0, 3.0],
            [0.0, 2.0],
        )?;
        let origin_v = wedge
            .vertices()
            .ids()
            .find(|&v| {
                wedge
                    .vertex(v)
                    .is_ok_and(|vt| vt.point.distance(Point3::ZERO) < 1e-6)
            })
            .expect("origin vertex");
        let base_e = vertex::edges(&wedge, origin_v, None)?
            .into_iter()
            .find(|&e| {
                leaving(&kernel, &wedge, e, origin_v)
                    .ok()
                    .flatten()
                    .is_some_and(|t| (t - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-6)
            })
            .expect("base edge along +X");
        let slant_e = vertex::edges(&wedge, origin_v, None)?
            .into_iter()
            .find(|&e| {
                leaving(&kernel, &wedge, e, origin_v)
                    .ok()
                    .flatten()
                    .is_some_and(|t| t.x > 0.5 && t.y > 0.2)
            })
            .expect("slanted edge");

        let unblended = corner_reach_factor(&kernel, &wedge, base_e, origin_v, &[base_e], 1.0)?;
        assert!(
            (unblended - 3.0).abs() < 1e-9,
            "expected cot(atan(1/3)) = 3.0 for unblended acute side edge, got {unblended}"
        );
        let blended =
            corner_reach_factor(&kernel, &wedge, base_e, origin_v, &[base_e, slant_e], 1.0)?;
        let expected_blended = 3.0 + 10.0_f64.sqrt();
        assert!(
            (blended - expected_blended).abs() < 1e-9,
            "expected cot(a/2) = {expected_blended} for blended acute corner, got {blended}"
        );

        // At a 60-degree wedge (base 1, height sqrt(3)), cot(60°) < 1 so unblended stays 1.0.
        let wide = create_wedge(
            &mut kernel,
            Point3::ZERO,
            [1.0, 3.0_f64.sqrt(), 2.0],
            [1.0, 1.0],
            [0.0, 2.0],
        )?;
        let wide_v = wide
            .vertices()
            .ids()
            .find(|&v| {
                wide.vertex(v)
                    .is_ok_and(|vt| vt.point.distance(Point3::ZERO) < 1e-6)
            })
            .expect("wide origin vertex");
        let wide_base = vertex::edges(&wide, wide_v, None)?
            .into_iter()
            .find(|&e| {
                leaving(&kernel, &wide, e, wide_v)
                    .ok()
                    .flatten()
                    .is_some_and(|t| (t - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-6)
            })
            .expect("wide base edge");
        let wide_unblended =
            corner_reach_factor(&kernel, &wide, wide_base, wide_v, &[wide_base], 1.0)?;
        assert!(
            (wide_unblended - 1.0).abs() < 1e-9,
            "expected 1.0 when unblended angle >= 45°, got {wide_unblended}"
        );
        Ok(())
    }

    /// #34107: on an R=25 sphere minus an r=15 cylinder at z=10.1, the cylinder seam edge at
    /// x=+15, z=10.1 lies inside the rolling-ball band strictly above r = 297.99 / 80 = 3.724875.
    /// `short_seam_piece_faces` must leave r = 2.0 untouched, select the cylinder seam at r = 6.0
    /// and r = 8.0, and refuse joining when pieces ask for different sizes or chamfer sides.
    #[test]
    fn seam_inside_band_leaves_small_radius_untouched_and_turns_swallowed_cylinder_seam(
    ) -> Result<()> {
        use crate::boolean::api_brep::boolean_difference;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::{create_cylinder_on, create_sphere};

        let mut kernel = Kernel::default();
        let sphere = create_sphere(&mut kernel, Point3::ZERO, 25.0)?;
        let frame = Axis2Placement::new(
            Point3::new(0.0, -30.0, 10.1),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
        );
        let cutter = create_cylinder_on(&mut kernel, &frame, 15.0, 60.0)?;
        let mut body = boolean_difference(&mut kernel, sphere, cutter)?;
        body.set_editing_enabled(true);

        let mut rim_edges = Vec::new();
        let mut split_vertex = None;
        for &e in &body.edge_list().to_vec() {
            if edge::is_seam(&kernel, &mut body, e)? {
                continue;
            }
            let fs = edge::faces(&body, e, None)?;
            if fs.len() == 2 && on_cones_or_spheres(&body, e)? {
                split_vertex = edge::start_vertex(&body, e)?;
            } else if fs.len() == 2 {
                rim_edges.push(e);
            }
        }
        let split_v = split_vertex.expect("cylinder seam-split vertex");
        assert!(rim_edges.len() >= 2);

        // Control: at r = 2.0 (< 3.724875), the cylinder rail crosses the seam -> untouched.
        assert!(
            short_seam_piece_faces(&kernel, &mut body, &rim_edges, &[2.0], PieceLength::Short)?
                .is_empty(),
            "r = 2.0 crosses the cylinder seam and must not trigger seam turning"
        );

        // Above r = 3.724875 the seam is seen from geometry alone: left where it is on a blend's
        // first try, taken off the chain on its second.
        for r in [6.0, 8.0] {
            let (left, seen) = with_band_seams(false, || {
                short_seam_piece_faces(&kernel, &mut body, &rim_edges, &[r], PieceLength::Short)
            });
            assert!(left?.is_empty(), "r = {r}: taken on the first try");
            assert!(seen, "r = {r}: the swallowed cylinder seam is not seen");
            let (taken, _) = with_band_seams(true, || {
                short_seam_piece_faces(&kernel, &mut body, &rim_edges, &[r], PieceLength::Short)
            });
            assert!(!taken?.is_empty(), "r = {r}: not taken on the second try");
        }
        let (small, seen) = with_band_seams(true, || {
            short_seam_piece_faces(&kernel, &mut body, &rim_edges, &[2.0], PieceLength::Short)
        });
        assert!(small?.is_empty() && !seen, "r = 2.0 crosses the seam");

        // Unequal sizes on rim pieces must refuse joining the seam split.
        let mut mixed_sizes = body.clone_standing_for_self_keeping_definitions()?;
        let reaches: Vec<f64> = (0..rim_edges.len()).map(|i| 6.0 + i as f64).collect();
        assert!(
            with_band_seams(true, || chain_off_short_seam_pieces(
                &mut kernel,
                &mut mixed_sizes,
                &rim_edges,
                &reaches,
                &[],
                PieceLength::Short
            ))
            .0?
            .is_none(),
            "must refuse joining a seam split with unequal sizes"
        );

        // Equal sizes at r = 6.0 join the seam split and remove `split_v`.
        let kept = with_band_seams(true, || {
            chain_off_short_seam_pieces(
                &mut kernel,
                &mut body,
                &rim_edges,
                &[6.0],
                &[],
                PieceLength::Short,
            )
        })
        .0?
        .expect("r = 6.0 must join the swallowed cylinder seam split");
        assert!(!body.vertex_list().contains(&split_v));
        assert!(kept.len() < rim_edges.len());
        Ok(())
    }
}
