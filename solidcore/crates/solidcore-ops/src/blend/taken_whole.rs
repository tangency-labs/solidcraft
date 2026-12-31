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
//! Volumes of the limiting bodies (pinned in the blend tests): a block `L × W × H` (`L ≥ W`), its
//! four top edges chamfered at `W / 2`, keeps `L W (H − W/2) + W² (3L − W) / 12` (a hip roof);
//! rounded at `r = W / 2`, `L W (H − r) + π r² (L − W) / 2 + 8 r³ / 3` (at height `t` over the
//! rounds' axes the section is `2a × (L − W + 2a)`, `a = √(r² − t²)`).

use solidcore::blend::open_limit::{open_limit, OpenLimit};
use solidcore::blend::short_edges::{along, groups, Size};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::{edge, vertex};
use solidcore::EntityRef;
use solidcore::Vec3;

use super::{
    blend_expect, blend_impl_in, done, Blend, BlendOptions, Blended, ChamferCorner, Contract,
    Corners, EdgeOverflow, Expect, InTurn, LeftWithout, SplitEnds,
};
use crate::session::{read_body, with_body};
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
/// edge concave or curved, an end not a mitre of two picked edges at a convex corner), a blend alone is refused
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
    apart(body, order, kind, edges, each, options, OpenEnds::No)
}

/// Whether [`apart`] also takes blends with an end where no other picked edge meets them.
#[derive(Clone, Copy, PartialEq)]
enum OpenEnds<'a> {
    /// No: each end is a mitre of two, at a convex corner.
    No,
    /// Yes. The blend ends there as it does alone, on whatever stands there: the rib's end face, or
    /// the wall it runs into. The size is the limit of a face taken whole with a side left sharp, or
    /// near it.
    Yes(OpenLimitAsked<'a>),
}

/// The two ends of each picked edge.
pub(super) type PickedEnds = Vec<(Vec3, Vec3)>;

/// Where the edges at the places `edges` of `body`'s own list end; `None` where one is not there or
/// has no ends.
pub(super) fn picked_ends(body: &Body, edges: &[usize]) -> Result<Option<PickedEnds>> {
    read_body("taken_whole_picked_ends", body, |_, b| {
        let mut ends = Vec::new();
        for &i in edges {
            let Some(&e) = b.edge_list().get(i) else {
                return Ok(None);
            };
            let vertices = edge::vertices(b, e, None)?;
            let &[Some(from), Some(to)] = vertices.as_slice() else {
                return Ok(None);
            };
            ends.push((vertex::point(b, from)?, vertex::point(b, to)?));
        }
        Ok(Some(ends))
    })
}

/// Points along each picked edge ([`along`]).
pub(super) type PickedCurves = Vec<[Vec3; 5]>;

/// [`along`] of the edges at the places `edges` of `body`'s own list; `None` where one is not
/// there or has no curve.
pub(super) fn picked_curves(body: &Body, edges: &[usize]) -> Result<Option<PickedCurves>> {
    read_body("taken_whole_picked_curves", body, |k, b| {
        let list = b.edge_list();
        let picks: Option<Vec<_>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        match picks {
            Some(picks) => along(k, b, &picks),
            None => Ok(None),
        }
    })
}

/// What [`at_open_limit`] is told of the refusal it comes after.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct OpenLimitAsked<'a> {
    /// The blends were refused for their size, which says what to change unless they are at the
    /// limit itself.
    pub(super) too_large: bool,
    /// Where the picks ended when the refused call began ([`picked_ends`]), `None` where an `order`
    /// names them. Picks by place could name other edges after an edit in between. Only straight
    /// edges are taken, and a straight edge is the same one where its ends are.
    pub(super) ends: Option<&'a PickedEnds>,
}

/// [`at_limit_apart`] for blends that take a face whole though some of its sides stay sharp
/// (tangency-labs/solidcraft#41982): a rib's two long top edges and the edge at its end, chamfered at
/// half its width. The executive sizes no such face, so its limit is read off the face here
/// ([`open_limit`]). A round within the tolerance of the limit is built at it, as
/// [`at_limit_apart`]'s caller asks for one. `None` too where no such face is at its limit, and where
/// the picks are other edges than those refused ([`OpenLimitAsked::ends`]): the refusal stands.
///
/// # Errors
/// As [`at_limit_apart`].
pub(super) fn at_open_limit(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    asked: OpenLimitAsked<'_>,
) -> Result<Option<Vec<usize>>> {
    let open = OpenEnds::Yes(asked);
    apart(body, order, kind, edges, each, options, open)
}

/// The size [`at_open_limit`] builds the blends of `size` at, `None` where it leaves them. `snapshot`
/// is a copy: reading its limit opens it to change.
fn open_size(
    snapshot: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    size: f64,
    too_large: bool,
) -> Result<Option<f64>> {
    let limit = with_body("taken_whole_open_limit", snapshot, |k, b| {
        let list = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<_>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        match picked {
            Some(picked) if picked.iter().all(|e| b.edge_list().contains(e)) => {
                open_limit(k, b, &picked, size, kind == Blend::Chamfer)
            }
            _ => Ok(None),
        }
    })?;
    Ok(match (limit, kind) {
        (Some(OpenLimit::At(limit)), Blend::Round) => Some(limit),
        (Some(OpenLimit::At(_)), _) => Some(size),
        (Some(OpenLimit::Near), _) if !too_large => Some(size),
        _ => None,
    })
}

/// [`at_limit_apart`], with blends of open ends too as `open` says.
fn apart(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    open: OpenEnds<'_>,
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
    let size = match open {
        OpenEnds::No => size,
        OpenEnds::Yes(OpenLimitAsked { too_large, ends }) => {
            if let Some(ends) = ends {
                if picked_ends(&snapshot, edges)?.as_ref() != Some(ends) {
                    return Ok(None);
                }
            }
            let order = copied_order.as_ref();
            match open_size(&snapshot, order, kind, edges, size, too_large)? {
                Some(size) => size,
                None => return Ok(None),
            }
        }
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
            // convex and straight: a blend that adds material, or of a curved edge, is not this
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
            let straight = edge::evaluation_curve(b, e)?
                .is_some_and(|c| matches!(c.kind(), solidcore::curve::curve::CurveKind::Line(_)));
            if !straight {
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
                if open != OpenEnds::No {
                    // the bodies intersected are a mitre: where three chamfers meet that is only
                    // what is asked for with that corner, where more do it never is
                    let facet = options.chamfer_corner == ChamferCorner::Facet;
                    if picks > 3 || (picks == 3 && facet) {
                        return Ok(Ok(None));
                    }
                    if picks == 1 {
                        continue;
                    }
                }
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
    let groups: Vec<Vec<usize>> = edges.iter().map(|&i| vec![i]).collect();
    let copied = (&snapshot, copied_order.as_ref());
    let made = built_apart(copied, kind, &groups, size, inner, InTurn::Yes)?;
    let Some(out) = made else {
        return Ok(None);
    };
    let Some(made) = finished(&out, expect, options.contract)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// `snapshot` with the blends of each of `groups` (edges through its order) built alone on a copy
/// of it, the copies intersected; the faces they made are marked ([`mark_made`]). `None` where a
/// group is refused or an intersection gives nothing.
fn built_apart(
    (snapshot, order): (&Body, Option<&crate::Order>),
    kind: Blend,
    groups: &[Vec<usize>],
    size: f64,
    options: BlendOptions,
    in_turn: InTurn,
) -> Result<Option<Body>> {
    let mut out: Option<Body> = None;
    for group in groups {
        let (alone, mapped) = match order {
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
                group,
                &[size],
                &[],
                &[],
                Corners::Filled,
                options,
                in_turn,
                SplitEnds::No,
            )
        });
        let made = match alone_made {
            Ok(made) => made.made,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        };
        mark_made(&alone, &made)?;
        out = Some(match out {
            None => alone,
            Some(so_far) => match intersected(so_far, alone)? {
                Some(both) => both,
                None => return Ok(None),
            },
        });
    }
    Ok(out)
}

/// (#17995) The blends `kind` of one size `each` on the edges at `edges` of `body` (through
/// `order`), refused together because one edge among them is so short that the corners at its ends
/// take all of it: built in the groups the kernel lays out ([`groups`]), each on a copy of the part,
/// and the copies intersected. `body` takes the result; the faces the blends made, by index in its
/// face list. `None`, `body` untouched, where no edge is that short, the kernel lays out no groups,
/// one of them is refused or an intersection gives nothing, or the picks no longer run where they did
/// when the refused call began (`curves`, [`picked_curves`], `None` where an `order` names them).
/// Unlike [`OpenLimitAsked::ends`] that is the whole edge, for arcs are taken too.
///
/// # Errors
/// A blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn apart_at_short_edges(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    curves: Option<&PickedCurves>,
) -> Result<Option<Vec<usize>>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    let reach = match kind {
        Blend::Round => Size::Radius(size),
        Blend::Chamfer => Size::Distance(size),
        _ => return Ok(None),
    };
    if edges.len() < 3 || each.iter().any(|&r| r != size) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    if curves.is_some() && picked_curves(&snapshot, edges)?.as_ref() != curves {
        return Ok(None);
    }
    let planned = with_body("apart_at_short_edges", &snapshot, |k, b| {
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
        let Some(planned) = groups(k, b, &picked, reach)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((planned, expect))))
    })??;
    let Some((planned, expect)) = planned else {
        return Ok(None);
    };
    let planned: Vec<Vec<usize>> = planned
        .iter()
        .map(|g| g.iter().filter_map(|&i| edges.get(i).copied()).collect())
        .collect();
    // the caller's judge is asked of the body it keeps ([`done`] in [`finished`])
    let inner = BlendOptions {
        judge: None,
        // a group of one edge rolls past a face lower than its size, as the edges asked together do
        edge_overflow: EdgeOverflow::RollPast,
        ..options
    };
    let copied = (&snapshot, copied_order.as_ref());
    let Some(out) = built_apart(copied, kind, &planned, size, inner, InTurn::No)? else {
        return Ok(None);
    };
    let Some(made) = finished(&out, expect, options.contract)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// The blends of `left`'s edges added to `body`, on which a larger blend of the same call, going
/// first past its faces, took those edges off whole and left material their own blends take off
/// (#33887): each built alone on the body before the blends, and what is left by it intersected
/// with `body`. Every asked edge is convex, so a blend only takes material off, and the
/// intersection is the part less what each takes: a 10 x 10 x 3 block with a top edge and the
/// upright at its end both rounded at 3.5 keeps 269.975402 of its 300, where the top edge's round
/// alone leaves 273.770982. `body` takes the result; the faces all the blends made, by index in its
/// face list (`made` are those it has now). `None`, `body` untouched, where one alone is refused
/// or an intersection gives nothing, or where the blends `body` has took more off than each of them
/// takes alone: two rounds wider than the face between them can run through each other and come out
/// wrong (tangency-labs/solidcraft#40783), and taking more off would put the part further off.
///
/// # Errors
/// A blend's cancellation, the session running out of fuel, a kernel failure of the
/// intersection or the check, and [`Error::ChangedMeanwhile`] where `body` changed meanwhile.
pub(super) fn with_taken_edges(
    body: &Body,
    kind: Blend,
    made: &[usize],
    left: LeftWithout,
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (mut out, seen) = body.copy_counted()?;
    mark_made(&out, made)?;
    let input = Body::new(left.input);
    let expect = with_body("taken_edges", &input, |k, b| {
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(expect))
    })??;
    let inner = BlendOptions {
        judge: None,
        edge_overflow: EdgeOverflow::RollPast,
        ..options
    };
    let alone_at = |edge: usize, size: f64| -> Result<(Body, Blended)> {
        let alone = input.copy()?;
        let blended = crate::attempts::run("ops.blend.taken_edge_alone", || {
            blend_impl_in(
                &alone,
                None,
                kind,
                &[edge],
                &[size],
                &[],
                &[],
                Corners::Filled,
                inner,
                InTurn::Yes,
                SplitEnds::No,
            )
        })?;
        Ok((alone, blended))
    };
    if !left.together.is_empty() {
        let mut alone = Vec::with_capacity(left.together.len());
        for &(edge, size) in &left.together {
            alone.push(alone_at(edge, size)?.0.volume(VOLUME_ACCURACY)?);
        }
        let (whole, made) = (input.volume(VOLUME_ACCURACY)?, out.volume(VOLUME_ACCURACY)?);
        if takes_more_than_each(whole, made, &alone) {
            return Ok(None);
        }
    }
    for (_, edge, size) in left.edges {
        let (alone, blended) = alone_at(edge, size)?;
        mark_made(&alone, &blended.made)?;
        out = match intersected(out, alone)? {
            Some(both) => both,
            None => return Ok(None),
        };
    }
    let Some(made) = finished(&out, expect, options.contract)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// The relative accuracy [`with_taken_edges`] measures its volumes to.
const VOLUME_ACCURACY: f64 = 1e-6;

/// Whether a part of volume `whole`, blended to `made` by blends that alone would leave `alone`, has
/// lost more than all of them take off together. A blend of convex edges takes no more beside others
/// than it does alone (a corner's ball takes less than its rounds one by one), so such a part is
/// wrong. By more than a thousandth of what they take: the volumes are measured, not exact.
#[allow(
    clippy::float_arithmetic,
    reason = "measured volumes compared with one another, not a geometric quantity (docs/layers.md)"
)]
fn takes_more_than_each(whole: f64, made: f64, alone: &[f64]) -> bool {
    let each: f64 = alone.iter().map(|v| whole - v).sum();
    whole - made > each * 1.001
}

/// Marks the faces of `body` a blend `made` (by index in its face list), for [`finished`].
pub(super) fn mark_made(body: &Body, made: &[usize]) -> Result<()> {
    with_body("taken_whole_at_limit", body, |_, b| {
        let faces = b.face_list().to_vec();
        for f in made.iter().filter_map(|&m| faces.get(m)) {
            b.add_attribute(
                EntityRef::Face(*f),
                Attribute::application(TAKEN_WHOLE_MADE_ID, Behavior::Copy, TakenWholeMade),
            )?;
        }
        Ok(Ok::<_, Error>(()))
    })?
}

/// The intersection of two blended copies of one part; `None` where nothing is left.
fn intersected(a: Body, b: Body) -> Result<Option<Body>> {
    crate::attempts::run_opt("ops.blend.taken_whole_intersect", || {
        crate::boolean::boolean(a, b, BooleanOp::Intersect)
    })
}

/// `body` finished as a blend's result, `expect` of it: the faces marked by [`mark_made`], by index in
/// its face list, their marks taken off; `None` where it has none.
pub(super) fn finished(
    body: &Body,
    expect: Expect,
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    with_body("taken_whole_at_limit", body, |k, b| {
        let finished = crate::attempts::run("ops.blend.taken_whole_done", || {
            done(k, b, expect, contract)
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
    })?
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use solidcore::primitive::api_primitives as primitives;
    use solidcore::Kernel;

    /// A rib 15 x 2 x 10, its two long top edges and one at an end chamfered at half its width.
    /// Picked by their places in the body's own list, they are taken only while those places hold
    /// the edges the refused call was asked for: not on a rib that another call moved in between.
    #[test]
    fn picks_by_place_are_left_after_an_edit_in_between() {
        let rib_at = |x: f64| {
            let mut k = Kernel::default();
            let corner = Vec3::new(x, 0.0, 0.0);
            Body::from_kernel(primitives::create_box(&mut k, corner, 15.0, 2.0, 10.0).unwrap())
        };
        let body = rib_at(0.0);
        let count = read_body("the rib's edges", &body, |_, b| {
            Ok(Some(b.edge_list().len()))
        })
        .unwrap();
        let all: Vec<usize> = (0..count.unwrap()).collect();
        let mut edges = Vec::new();
        for (i, (from, to)) in picked_ends(&body, &all)
            .unwrap()
            .unwrap()
            .into_iter()
            .enumerate()
        {
            let on_top = from.z > 9.0 && to.z > 9.0;
            let at_the_near_end = from.x < 1.0 && to.x < 1.0;
            if on_top && !at_the_near_end {
                edges.push(i);
            }
        }
        assert_eq!(edges.len(), 3);
        let ends = picked_ends(&body, &edges).unwrap().unwrap();
        let chamfered = |body: &Body| {
            let asked = OpenLimitAsked {
                too_large: true,
                ends: Some(&ends),
            };
            let options = BlendOptions::default();
            at_open_limit(
                body,
                None,
                Blend::Chamfer,
                &edges,
                &[1.0; 3],
                options,
                asked,
            )
            .unwrap()
        };
        let moved = rib_at(1.0);
        assert!(chamfered(&moved).is_none());
        assert!((moved.volume(1e-12).unwrap() - 300.0).abs() < 1e-9);
        assert!(chamfered(&body).is_some());
        // 300, less two bevels of 1 / 2 x 15 and the end's, but for the corners they share
        let left = 300.0 - 15.0 - 1.0 / 3.0;
        assert!((body.volume(1e-12).unwrap() - left).abs() < 1e-9);
    }

    /// The upper edges of a 30 x 20 x 10 block with a 1 mm chamfer on one upright and an arc for its
    /// right side, rounded by 2: where the picks ran along another arc between the same ends when
    /// they were read, the arc there now isn't taken for the one picked, and the part stays as it is.
    #[test]
    #[allow(clippy::disallowed_methods)] // the outline of the part, not ops geometry
    fn a_picked_arc_is_not_mistaken_for_another_between_the_same_ends() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        // the right side bulges by 1 in its middle
        let body = {
            let out = 1.0;
            let corners = [
                (1.0, 0.0),
                (30.0, 0.0),
                (30.0, 20.0),
                (0.0, 20.0),
                (0.0, 1.0),
            ];
            let point = |(x, y): (f64, f64)| Vec2::new(x, y);
            let radius = (100.0 + out * out) / (2.0 * out);
            let half = solidcore::math::det::asin(10.0 / radius);
            let mut segs = Vec::new();
            for (i, &from) in corners.iter().enumerate() {
                segs.push(if i == 1 {
                    Seg2::Arc {
                        center: Vec2::new(30.0 + out - radius, 10.0),
                        radius,
                        start: -half,
                        sweep: 2.0 * half,
                    }
                } else {
                    Seg2::Line {
                        a: point(from),
                        b: point(corners[(i + 1) % 5]),
                    }
                });
            }
            let region = Region2 {
                outer: Loop2 { segs },
                holes: Vec::new(),
            };
            crate::prism::extrude_planar_regions(&Plane::XY, &[region], 0.0, 10.0).unwrap()
        };
        let count = read_body("the part's edges", &body, |_, b| {
            Ok(Some(b.edge_list().len()))
        })
        .unwrap();
        let all: Vec<usize> = (0..count.unwrap()).collect();
        let on_top = |curve: &[Vec3; 5]| curve.iter().all(|p| p.z > 9.0);
        let curves = picked_curves(&body, &all).unwrap().unwrap();
        let edges: Vec<usize> = all.into_iter().filter(|&i| on_top(&curves[i])).collect();
        assert_eq!(edges.len(), 5);
        let curves = picked_curves(&body, &edges).unwrap().unwrap();
        let rounded = |curves: &PickedCurves| {
            let options = BlendOptions::default();
            let round = Blend::Round;
            apart_at_short_edges(&body, None, round, &edges, &[2.0; 5], options, Some(curves))
                .unwrap()
        };
        let mut other = curves.clone();
        let arc = other.iter_mut().find(|along| along[2].x > 30.5).unwrap();
        for at in &mut arc[1..4] {
            at.x += 0.5;
        }
        let before = body.volume(1e-10).unwrap();
        assert!(rounded(&other).is_none());
        assert!((body.volume(1e-10).unwrap() - before).abs() < 1e-9);
        assert!(rounded(&curves).is_some());
    }
}
