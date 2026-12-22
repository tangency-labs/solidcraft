//! Not upstream (tangency-labs/solidcraft#20515): a concave round refused because its end on
//! the wall of an opening cut beside it overflows the edge where one of its faces meets that
//! wall ([`RoomReason::EndOverflowsSideEdge`]), built as the part is drawn: the round on the
//! part before the opening was cut, the opening then cut through it.
//!
//! The kernel plans it ([`solidcore::blend::past_opening`]: the opening's column, the
//! material of the round's two faces carried on across it, and of the faces the opening's walls
//! rise to); here the steps are built with the booleans: the part filled with that material
//! within the column, below those faces (the part's own outline), the part's curves the fill
//! cut at the column's sides joined again ([`join_run_on`]), the round on the filled part (the
//! picked edges and their run-on inside the column), and the column less the part as it was cut
//! away again. The column's sides are the opening's own walls, so nothing of the fill is left
//! outside the opening, and the round outside the column is the one on the part before the
//! opening was cut.

use solidcore::blend::fill_past_rim::Piece;
use solidcore::blend::past_opening::{edges_through, join_run_on, plan, PastOpening, Support};
use solidcore::blend::through_opening::{self, ThroughOpening};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::{EntityRef, Vec3};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

use super::{
    blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn, SplitEnds,
    TURN_OVER_ANGLE,
};
use crate::measure::PointClass;
use crate::session::with_body;
use crate::sweep::Curve;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces the round on the filled part made, carried through the cut
/// that takes the fill away again; below [`super::FIRST_PASS_FACE_ID`].
const PAST_MADE_ID: u64 = ids::USER_1 - 8;

/// The mark of [`PAST_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct PastMade;

impl AttributeHandlers for PastMade {}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn r3(v: Vec3) -> solidcore_record::Vec3 {
    solidcore_record::Vec3::new(v.x, v.y, v.z)
}

fn v2(q: [f64; 2]) -> Vec2 {
    Vec2::new(q[0], q[1])
}

/// The opening's column: its floor's outline extruded along the walls' direction.
fn column(p: &PastOpening) -> Result<Body> {
    column_from(&p.profile, p.frame, p.levels)
}

fn outline(pieces: &[Piece]) -> Loop2 {
    let seg = |piece: &Piece| match *piece {
        Piece::Line { a, b } => Seg2::Line { a: v2(a), b: v2(b) },
        Piece::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center: v2(center),
            radius,
            start,
            sweep,
        },
    };
    Loop2 {
        segs: pieces.iter().map(seg).collect(),
    }
}

fn column_from(profile: &[Vec<Piece>], frame: [Vec3; 3], levels: [f64; 2]) -> Result<Body> {
    let mut loops = profile.iter().map(|l| outline(l));
    let Some(outer) = loops.next() else {
        return Err(Error::Exception);
    };
    let region = Region2 {
        outer,
        holes: loops.collect(),
    };
    let [origin, x, y] = frame;
    crate::prism::extrude_planar_regions(
        &Plane {
            origin: r3(origin),
            x: r3(x),
            y: r3(y),
        },
        &[region],
        levels[0],
        levels[1],
    )
}

/// The opening of `p` as a solid, one side face to each piece of its rim and so to each of its
/// walls: a round hole's wall is one face, which [`column`]'s planar union would halve.
fn opening_column(p: &ThroughOpening) -> Result<Body> {
    let [origin, x, y] = p.frame;
    let plane = Plane {
        origin: r3(origin),
        x: r3(x),
        y: r3(y),
    };
    crate::prism::extrude_outline(&plane, &outline(&p.profile), p.levels)
}

/// The material of one of the round's faces carried on, within `column`: `None` where a
/// boolean gives nothing.
fn within(column: &Body, s: Support) -> Result<Option<Body>> {
    match s {
        Support::Behind {
            origin,
            x,
            y,
            outline,
            from,
            to,
        } => {
            let behind = crate::prism::extrude_planar_regions(
                &Plane {
                    origin: r3(origin),
                    x: r3(x),
                    y: r3(y),
                },
                &[Region2 {
                    outer: Loop2::polygon(&outline.map(v2)),
                    holes: Vec::new(),
                }],
                from,
                to,
            )?;
            crate::boolean::boolean(column.copy()?, behind, BooleanOp::Intersect)
        }
        Support::Turned {
            axis_from,
            rim_from,
            rim_to,
            axis_to,
            axis,
            inside,
        } => {
            let line = |p: Vec3, q: Vec3| Curve::Line {
                start: a3(p),
                end: a3(q),
            };
            // a rim at the axis (a cone's apex, given as the axis point itself) closes the
            // profile there
            let corners = [axis_from, rim_from, rim_to, axis_to];
            let mut points: Vec<Vec3> = Vec::with_capacity(4);
            for p in corners {
                if points.last().is_none_or(|q| *q != p) {
                    points.push(p);
                }
            }
            let profile: Vec<Curve> = (0..points.len())
                .filter_map(|i| {
                    let (p, q) = (points.get(i)?, points.get((i + 1) % points.len())?);
                    (p != q).then(|| line(*p, *q))
                })
                .collect();
            let turned = crate::sweep::revolve(
                &profile,
                a3(axis_from),
                a3(axis),
                std::f64::consts::TAU,
                true,
            )?;
            let op = if inside {
                BooleanOp::Intersect
            } else {
                BooleanOp::Subtract
            };
            crate::boolean::boolean(column.copy()?, turned, op)
        }
    }
}

/// The concave round of `each` (one radius) on the edges at `edges` of `body` (through
/// `order`), refused as overflowing its end on an opening's wall, built as the module says.
/// `body` takes the result; the faces the round made, by index in its face list. `None`,
/// `body` untouched, where the kernel plans no such end, a boolean gives nothing, the edges are
/// not found again on the filled part, or the round there is refused.
///
/// # Errors
/// The round's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn round_past_opening(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    let Some(&radius) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != radius) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("round_past_opening", &snapshot, |k, b| {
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
        let Some(plans) = plan(k, b, &picked, radius)? else {
            return Ok(Ok(None));
        };
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((plans, mids, expect))))
    })??;
    let Some((plans, mids, expect)) = planned else {
        return Ok(None);
    };
    // the part filled within each column with its round's two faces' material, and the
    // column less the part (what the opening took), cut away again at the end
    let mut filled = snapshot.copy()?;
    let mut columns = Vec::with_capacity(plans.len());
    let mut tools = Vec::with_capacity(plans.len());
    for p in &plans {
        let col = column(p)?;
        // the end lies on the opening's wall: a step past it is in the opening; (T-7369) an end
        // the plan reads as an opening's that is none (a closed corner of the part, the step
        // past it in the part) is left to the round as it is
        if snapshot.classify_point(a3(p.beyond))? != PointClass::Outside
            || col.classify_point(a3(p.beyond))? != PointClass::Inside
        {
            continue;
        }
        'support: for s in p.supports {
            // (T-7369) a face whose material the column does not reach (the wall a pocket's
            // rim only touches) fills nothing
            let Some(mut fill) = within(&col, s)? else {
                continue;
            };
            // below the part's top over the opening
            for &lid in &p.lids {
                let Some(under) = within(&fill, lid)? else {
                    continue 'support;
                };
                fill = under;
            }
            let Some(joined) = crate::boolean::boolean(filled, fill, BooleanOp::Union)? else {
                return Ok(None);
            };
            filled = joined;
        }
        let Some(tool) =
            crate::boolean::boolean(col.copy()?, snapshot.copy()?, BooleanOp::Subtract)?
        else {
            return Ok(None);
        };
        columns.push(col);
        tools.push(tool);
    }
    if columns.is_empty() {
        return Ok(None);
    }
    // the part's curves the fill cut at the columns' sides, joined again
    let points = with_body("round_past_opening", &filled, |_, b| {
        let mut out = Vec::new();
        for v in b.vertex_list().to_vec() {
            out.push(a3(solidcore::topology::vertex::point(b, v)?));
        }
        Ok(Ok::<_, Error>(out))
    })??;
    let mut on_column = Vec::new();
    for (i, q) in points.into_iter().enumerate() {
        for col in &columns {
            if col.classify_point(q)? != PointClass::Outside {
                on_column.push(i);
                break;
            }
        }
    }
    with_body("round_past_opening", &filled, |k, b| {
        let list = b.vertex_list().to_vec();
        let at: Vec<_> = on_column
            .iter()
            .filter_map(|&i| list.get(i).copied())
            .collect();
        join_run_on(k, b, &at)?;
        Ok(Ok::<_, Error>(()))
    })??;
    // the picked edges on the filled part, and their run-on within the columns
    let tolerance = plans.iter().map(|p| p.tolerance).fold(0.0_f64, f64::max);
    let found = with_body("round_past_opening", &filled, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::new();
        for m in &mids {
            let through = edges_through(k, b, Vec3::new(m[0], m[1], m[2]), tolerance)?;
            if through.is_empty() {
                return Ok(Ok::<_, Error>(None));
            }
            for e in through {
                if let Some(i) = native.iter().position(|&n| n == e) {
                    if !at.contains(&i) {
                        at.push(i);
                    }
                }
            }
        }
        Ok(Ok(Some(at)))
    })??;
    let Some(mapped) = found else {
        return Ok(None);
    };
    let chain = crate::blend::tangent_chain(&filled, None, &mapped, &[], TURN_OVER_ANGLE)?;
    let mut at = mapped.clone();
    for &i in &chain.members {
        if at.contains(&i) {
            continue;
        }
        let mid = with_body("round_past_opening", &filled, |k, b| {
            let Some(&e) = b.edge_list().get(i) else {
                return Ok(Ok::<_, Error>(None));
            };
            Ok(Ok(edge_point(k, b, e)?))
        })??;
        let Some(mid) = mid else {
            continue;
        };
        let mut inside = false;
        for col in &columns {
            if col.classify_point(mid)? == PointClass::Inside {
                inside = true;
                break;
            }
        }
        if inside {
            at.push(i);
        }
    }
    let sizes = vec![radius; at.len()];
    // the caller's judge is asked of the body it keeps, the openings cut again ([`done`]
    // below), not of the filled part the round is built on
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let rounded = match blend_impl_in(
        &filled,
        None,
        Blend::Round,
        &at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        split,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    finish_replay((body, seen), filled, rounded, tools, expect, options)
}

/// A convex planar round across certified through openings, after every older retry.
pub(super) fn round_through_openings(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    use crate::session::read_locked;

    let Some(&radius) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != radius) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("round_through_openings", &snapshot, |k, b| {
        let native = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::new();
        for &i in edges {
            let Some(&e) = native.get(i) else {
                return Ok(Ok(None));
            };
            if !b.edge_list().contains(&e) {
                return Ok(Ok(None));
            }
            picked.push(e);
        }
        let Some(plans) = through_opening::plan(k, b, &picked, radius)? else {
            return Ok(Ok(None));
        };
        if plans.is_empty() {
            return Ok(Ok(None));
        }
        let mut mids = Vec::new();
        for e in picked {
            let Some(mid) = edge_point(k, b, e)? else {
                return Ok(Ok(None));
            };
            mids.push(mid);
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((plans, mids, expect))))
    })??;
    let Some((plans, mids, expect)) = planned else {
        return Ok(None);
    };
    let mut filled = snapshot.copy()?;
    let mut tools = Vec::new();
    for p in &plans {
        let col = opening_column(p)?;
        // An extra lump in the void invalidates the certificate for this snapshot.
        if crate::boolean::boolean(col.copy()?, snapshot.copy()?, BooleanOp::Intersect)?.is_some() {
            return Ok(None);
        }
        let inherited = with_body("round_through_openings", &col, |k, b| {
            read_locked(&snapshot, |source| {
                through_opening::inherit(k, source, b, p)
            })
        })?;
        if !inherited {
            return Ok(None);
        }
        let Some(joined) = crate::boolean::boolean(filled, col.copy()?, BooleanOp::Union)? else {
            return Ok(None);
        };
        filled = joined;
        tools.push(col);
    }
    let vanished = with_body("round_through_openings", &filled, |k, b| {
        read_locked(&snapshot, |source| {
            through_opening::vanished(k, source, b, &plans)
        })
    })?;
    if !vanished {
        return Ok(None);
    }
    let tolerance = plans.iter().map(|p| p.tolerance).fold(0.0_f64, f64::max);
    let mapped = with_body("round_through_openings", &filled, |k, b| {
        let mut at = Vec::new();
        for &mid in &mids {
            // The original edge did not touch any rim; filling cannot change its location.
            let found = edges_through(k, b, Vec3::new(mid[0], mid[1], mid[2]), tolerance)?;
            if found.is_empty() {
                return Ok(Ok(None));
            }
            for e in found {
                let Some(i) = b.edge_list().iter().position(|&n| n == e) else {
                    return Ok(Ok(None));
                };
                if !at.contains(&i) {
                    at.push(i);
                }
            }
        }
        Ok(Ok::<_, Error>(Some(at)))
    })??;
    let Some(at) = mapped else {
        return Ok(None);
    };
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let rounded = match blend_impl_in(
        &filled,
        None,
        Blend::Round,
        &at,
        &vec![radius; at.len()],
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        split,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        // a hole or a boss that was not filled can still keep the round from the closed form
        Err(_) => {
            let each = vec![radius; at.len()];
            match super::rounds_clear_of_curved(&filled, None, &at, &each, inner)? {
                Some(made) => made.made,
                None => return Ok(None),
            }
        }
    };
    finish_replay((body, seen), filled, rounded, tools, expect, options)
}

/// Keep the made-face marks through the recut, heal cusps, check and publish atomically.
fn finish_replay(
    target: (&Body, u64),
    filled: Body,
    rounded: Vec<usize>,
    tools: Vec<Body>,
    expect: crate::body::Expect,
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (body, seen) = target;
    with_body("round_past_opening", &filled, |_, b| {
        let faces = b.face_list().to_vec();
        for i in &rounded {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(PAST_MADE_ID, Behavior::Copy, PastMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })??;
    // the openings cut again
    let mut out = filled;
    for tool in tools {
        let Some(cut) = crate::boolean::boolean(out, tool, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = cut;
    }
    // (T-7369) where the opening's rim touches the chain, its wall and the round both run
    // tangent to the round's other face at the touch, and the curve they meet in turns sharply
    // there: the edge is split at that turn, exactly ([`crate::heal::heal_curve_cusps`], which
    // keeps the body where it passes the check or nothing is better). The heal only ever helps:
    // where it fails, the unhealed body goes on to the same finish check as before it was added
    // (a stop still stops)
    let note = crate::session::note();
    let healed = out
        .to_record()
        .and_then(|(_, cut_order)| crate::heal::heal_curve_cusps(&out, &cut_order));
    match healed {
        Ok((Some(healed), _)) => out = healed.body,
        Ok((None, _)) => {}
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(_) => crate::session::note_back(note),
    }
    let made = with_body("round_past_opening", &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == PAST_MADE_ID)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::boolean;
    use solidcore::blend::past_opening::runs_on_through;

    /// The foot of an upright 10 x 10 x 5 block standing on a 20 x 20 x 2 plate, two of its
    /// edges picked as an L. At their common vertex V = (5, 5, 2) three faces meet, the plate's
    /// top and the block's two walls, but there is no opening: the chain turns there from one
    /// wall to the other. Only a vertex where the chain runs on between the same two faces, the
    /// third face an opening's wall (T-7369), is planned like an end: V is not, and no plan ends
    /// there.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own point matching, not ops geometry
    fn an_l_turn_of_a_wall_foot_is_not_planned_as_an_opening() {
        crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
            .unwrap();
        let plate = crate::make_box([0.0; 3], [20.0, 20.0, 2.0]).unwrap();
        let upright = crate::make_box([5.0, 5.0, 2.0], [10.0, 10.0, 5.0]).unwrap();
        let body = boolean(plate, upright, BooleanOp::Union).unwrap().unwrap();
        let ends = with_body("an_l_turn", &body, |k, b| {
            let near = |p: Vec3, q: [f64; 3]| p.distance(Vec3::new(q[0], q[1], q[2])) < 1e-9;
            let (v, x, y) = ([5.0, 5.0, 2.0], [15.0, 5.0, 2.0], [5.0, 15.0, 2.0]);
            let mut chain = Vec::new();
            let mut turn = None;
            for e in b.edge_list().to_vec() {
                let (Some(s), Some(t)) = (
                    solidcore::topology::edge::start_vertex(b, e)?,
                    solidcore::topology::edge::end_vertex(b, e)?,
                ) else {
                    continue;
                };
                let (p, q) = (b.vertex(s)?.point, b.vertex(t)?.point);
                let along = |a: [f64; 3], c: [f64; 3]| {
                    (near(p, a) && near(q, c)) || (near(p, c) && near(q, a))
                };
                if along(v, x) || along(v, y) {
                    chain.push(e);
                    turn = Some(if near(p, v) { s } else { t });
                }
            }
            assert_eq!(chain.len(), 2);
            let turn = turn.unwrap();
            assert_eq!(solidcore::topology::vertex::faces(b, turn)?.len(), 3);
            assert!(
                !runs_on_through(b, turn, &chain)?,
                "the L's turn read as a run-on"
            );
            let plans = plan(k, b, &chain, 1.0)?.unwrap_or_default();
            Ok(vec![plans
                .iter()
                .map(|p| [p.end.x, p.end.y, p.end.z])
                .collect::<Vec<[f64; 3]>>()])
        })
        .unwrap();
        for end in &ends[0] {
            let at_v = Vec3::new(end[0], end[1], end[2]).distance(Vec3::new(5.0, 5.0, 2.0)) < 1e-6;
            assert!(!at_v, "a plan ends at the L's turn: {ends:?}");
        }
    }
}
