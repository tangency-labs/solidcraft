//! Not upstream: blends that take a polygon face whole exactly at its limit, built as the face's
//! limiting topology.
//!
//! Every edge of a plane face bounded by straight edges blended, the face shrinks as the blends
//! grow, to a segment (the top of a 30 × 20 block, its four top edges rounded or chamfered at
//! 10: a roof's ridge) or to a point (a square top at half its side: a pyramid's apex). At that
//! size the kernel refuses the blends ([`RoomReason::FaceConsumed`](crate::RoomReason)): its
//! rails there have no length. Built here as the face's limiting topology: the face gone, the
//! blends meeting along the ridge or at the apex.
//!
//! The same build serves blends a little short of the limit that the traced build cannot make:
//! a strip of the face narrower than the kernel's fit margin left
//! ([`FilletSession::polygons_near_their_limit`](solidcore::blend::fillet_executive::session::FilletSession::polygons_near_their_limit)),
//! which the intersection keeps (or, narrower than its own tolerance, merges into the ridge).
//! Within the tolerance of the limit the caller asks for rounds at the limit itself, so their
//! rims are one edge rather than two surfaces a tolerance apart.
//!
//! The kernel decides the event from the face's own geometry
//! ([`FilletSession::polygons_taken_at_their_limit`](solidcore::blend::fillet_executive::session::FilletSession::polygons_taken_at_their_limit):
//! every face taken is taken within the edges' tolerance of its bound, none past it), so a
//! blend a part per billion either side of the limit is one coincidence with it, built the same
//! way. Here each blend is built alone, on a copy of the part, and the copies are intersected.
//! That is the blends together wherever they meet only at mitres: a convex blend removes only
//! material beside its own edge, and two blends meeting at a vertex whose third edge stays sharp
//! meet where each one's surface crosses the other's, which is what the intersection keeps. So
//! every picked edge is convex and each of its ends a vertex of three edges, two of them picked
//! (the face's), and the blends have one size. The third edge is convex too: at an inside corner
//! of the face (a plus's) a blend alone ends at the corner, where the blends together go on to
//! meet, and the intersection would keep the wedge between.
//!
//! Chamfers need no mitres: a chamfer of a straight edge between two planes, built alone, is the
//! part cut by the chamfer's plane, so the chamfers alone intersected are the part cut by every
//! chamfer's plane, corners of three chamfers included (a cube 6 across, its twelve edges
//! chamfered at 3: the rhombic dodecahedron `|x| + |y|, |y| + |z|, |z| + |x| <= 3` about its
//! centre). Every edge at their ends is convex, as a mitre's third edge is: at an inside corner
//! a chamfer alone ends at the corner, not at its plane.
//!
//! An edge of the face may be curved (a slab whose end is an arc, tangent to its sides or not):
//! its blend alone runs on past its ends, or meets a neighbour's across a smooth joint at one
//! section, as the blends together do, so the same intersection holds. The kernel names the event
//! there only where the straight edges alone decide the face's depth
//! ([`polygon_fit`](solidcore::blend::fillet_executive::session::fit_size::polygon_fit)).
//!
//! Volumes of the limiting bodies (pinned in the blend tests): a block `L × W × H` (`L ≥ W`), its
//! four top edges chamfered at `W / 2`, keeps `L W (H − W/2) + W² (3L − W) / 12` (a hip roof);
//! rounded at `r = W / 2`, `L W (H − r) + π r² (L − W) / 2 + 8 r³ / 3` (at height `t` over the
//! rounds' axes the section is `2a × (L − W + 2a)`, `a = √(r² − t²)`).

use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::{edge, vertex};
use solidcore::EntityRef;

use super::{
    blend_expect, blend_impl_in, done, Blend, BlendOptions, Corners, EdgeOverflow, InTurn,
    SplitEnds,
};
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces each blend alone made, carried through the intersections;
/// below [`super::round_into_wall`]'s.
const TAKEN_WHOLE_MADE_ID: u64 = ids::USER_1 - 10;

/// The mark of [`TAKEN_WHOLE_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct TakenWholeMade;

impl AttributeHandlers for TakenWholeMade {}

/// The blend `kind` of `each` (one size) on the edges at `edges` of `body` (through `order`),
/// which the kernel refused as taking polygon faces whole exactly at their limit, built as the
/// module says. `body` takes the result; the faces the blends made, by index in its face list.
/// `None`, `body` untouched, where the blends are not such (two sizes, fewer than two edges, an
/// edge concave or closed on itself, an end not a mitre of two picked edges at a convex corner), a blend alone is refused
/// or an intersection gives nothing.
///
/// # Errors
/// A blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn at_limit_apart(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    if edges.len() < 2
        || each.iter().any(|&r| r != size)
        || !matches!(kind, Blend::Round | Blend::Chamfer)
    {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("taken_whole_at_limit", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        for &e in &picked {
            // convex, with two ends: a blend that adds material, or of a whole rim, is not this
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
            if edge::is_closed(b, e)? {
                return Ok(Ok(None));
            }
            // a chamfer of a straight edge between planes, alone, is the part cut by its plane
            // (its ends cut through the planes it ends on), so the chamfers alone intersected
            // are the part cut by every chamfer's plane, however many meet at a convex corner
            let mut mitres = kind == Blend::Round;
            if kind == Blend::Chamfer {
                for f in edge::faces(b, e, None)? {
                    let planar = match solidcore::topology::face::p2::surface(b, f)? {
                        Some(surface) => surface.is_planar(k, solidcore::math::EFF_ZERO)?.is_planar,
                        None => false,
                    };
                    mitres |= !planar;
                }
            }
            // each end of any other a mitre: a vertex of three edges, two of them picked. No edge
            // at an end of either is concave: there the blend alone ends at the corner
            for v in edge::vertices(b, e, None)? {
                let Some(v) = v else {
                    return Ok(Ok(None));
                };
                let at = vertex::edges(b, v, None)?;
                let picks = at.iter().filter(|x| picked.contains(x)).count();
                if mitres && (at.len() != 3 || picks != 2) {
                    return Ok(Ok(None));
                }
                for third in at.into_iter().filter(|x| !picked.contains(x)) {
                    if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, third)? {
                        return Ok(Ok(None));
                    }
                }
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some(expect)))
    })??;
    let Some(expect) = planned else {
        return Ok(None);
    };
    // the caller's judge is asked of the body it keeps ([`done`] below)
    let inner = BlendOptions {
        judge: None,
        // rounds asked together roll past a face lower than their radius; one asked alone keeps
        // that face's far edge, another shape
        edge_overflow: EdgeOverflow::RollPast,
        ..options
    };
    let mut out: Option<Body> = None;
    for &i in edges {
        let (alone, mapped) = match copied_order.as_ref() {
            Some(o) => {
                let (copy, mapped) = snapshot.copy_with_order(o)?;
                (copy, Some(mapped))
            }
            None => (snapshot.copy()?, None),
        };
        let alone_made = crate::attempts::run("ops.blend.taken_whole_alone", || {
            blend_impl_in(
                &alone,
                mapped.as_ref(),
                kind,
                &[i],
                &[size],
                &[],
                &[],
                Corners::Filled,
                inner,
                InTurn::Yes,
                SplitEnds::No,
            )
        });
        let made = match alone_made {
            Ok(made) => made.made,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        };
        with_body("taken_whole_at_limit", &alone, |_, b| {
            let faces = b.face_list().to_vec();
            for f in made.iter().filter_map(|&m| faces.get(m)) {
                b.add_attribute(
                    EntityRef::Face(*f),
                    Attribute::application(TAKEN_WHOLE_MADE_ID, Behavior::Copy, TakenWholeMade),
                )?;
            }
            Ok(Ok::<_, Error>(()))
        })??;
        out = Some(match out {
            None => alone,
            Some(so_far) => {
                match crate::attempts::run_opt("ops.blend.taken_whole_intersect", || {
                    crate::boolean::boolean(so_far, alone, BooleanOp::Intersect)
                })? {
                    Some(both) => both,
                    None => return Ok(None),
                }
            }
        });
    }
    let Some(out) = out else {
        return Ok(None);
    };
    let made = with_body("taken_whole_at_limit", &out, |k, b| {
        let finished = crate::attempts::run("ops.blend.taken_whole_done", || {
            done(k, b, expect, options.contract)
        })?;
        if let Err(e) = finished {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TAKEN_WHOLE_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        if made.is_empty() {
            return Ok(Ok(None));
        }
        Ok(Ok(Some(made)))
    })??;
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
