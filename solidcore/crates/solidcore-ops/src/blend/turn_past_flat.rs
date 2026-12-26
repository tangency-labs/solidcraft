//! Not upstream (tangency-labs/solidcraft#41437): the convex rounds of a notch's rim refused
//! because one of them rolls off the flat face beside the rim before it reaches the corner where
//! the next one meets it.
//!
//! The kernel plans it ([`solidcore::blend::turn_past_flat`]: the walls of the notch in two
//! classes, and a prism behind each wall); here the steps are built with the booleans: the walls
//! of one class moved back by their prisms, the edges of the other class and their run-on along
//! those prisms rounded there, the same with the classes exchanged, and the two bodies joined.

use solidcore::blend::past_opening::edges_through;
use solidcore::blend::turn_past_flat::{faces_at, plan, Slab, Turned, BACK};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandlers, Behavior};
use solidcore::{EntityRef, Vec3};
use solidcore_record::{Loop2, Plane, Region2, Vec2};

use super::{
    blend_expect, blend_impl_in, done, edge_point, tag_step_end_faces, take_step_end_faces, Blend,
    BlendOptions, Corners, InTurn, SplitEnds, TURN_OVER_ANGLE,
};
use crate::measure::PointClass;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces a moved wall leaves where it was moved to: none may be left on
/// the finished part. Below the ids of the rounds in turns.
const MOVED_ID: u64 = ids::USER_1 - 12;

/// The mark of [`MOVED_ID`].
#[derive(Debug, Clone, PartialEq)]
struct Moved;

impl AttributeHandlers for Moved {}

/// The prism `slab`, the faces it stops at marked.
fn prism(turned: &Turned, slab: &Slab) -> Result<Body> {
    let [origin, x, y] = turned.frame;
    let r3 = |v: Vec3| solidcore_record::Vec3::new(v.x, v.y, v.z);
    let made = crate::prism::extrude_planar_regions(
        &Plane {
            origin: r3(origin),
            x: r3(x),
            y: r3(y),
        },
        &[Region2 {
            outer: Loop2::polygon(&slab.outline.map(|q| Vec2::new(q[0], q[1]))),
            holes: Vec::new(),
        }],
        slab.levels[0],
        slab.levels[1],
    )?;
    with_body("turn_past_flat", &made, |k, b| {
        for f in faces_at(k, b, &slab.stops, turned.tolerance)? {
            b.add_attribute(
                EntityRef::Face(f),
                Attribute::application(MOVED_ID, Behavior::Copy, Moved),
            )?;
        }
        Ok(Ok::<_, Error>(()))
    })??;
    Ok(made)
}

/// The edges of `part` through each of `points`, by index, one entry an edge: `None` where a
/// point has none.
fn through(part: &Body, points: &[[f64; 3]], tolerance: f64) -> Result<Option<Vec<usize>>> {
    with_body("turn_past_flat", part, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::new();
        for m in points {
            let edges = edges_through(k, b, Vec3::new(m[0], m[1], m[2]), tolerance)?;
            if edges.is_empty() {
                return Ok(Ok::<_, Error>(None));
            }
            for e in edges {
                if let Some(i) = native.iter().position(|&n| n == e) {
                    if !at.contains(&i) {
                        at.push(i);
                    }
                }
            }
        }
        Ok(Ok(Some(at)))
    })?
}

/// A point on the edge `i` of `part`.
fn point_on(part: &Body, i: usize) -> Result<Option<[f64; 3]>> {
    with_body("turn_past_flat", part, |k, b| {
        let Some(&e) = b.edge_list().get(i) else {
            return Ok(Ok::<_, Error>(None));
        };
        Ok(Ok(edge_point(k, b, e)?))
    })?
}

/// The rounds of `radius` on the edges `at` of `part`, the faces made marked: `false`, `part`
/// as it was, where they are refused.
fn round(part: &Body, at: &[usize], radius: f64, options: BlendOptions) -> Result<bool> {
    match blend_impl_in(
        part,
        None,
        Blend::Round,
        at,
        &vec![radius; at.len()],
        &[],
        &[],
        Corners::Filled,
        // the caller's judge is asked of the body it keeps
        BlendOptions {
            judge: None,
            ..options
        },
        InTurn::Yes,
        SplitEnds::No,
    ) {
        Ok(made) => {
            tag_step_end_faces(part, &made.made)?;
            Ok(true)
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(false),
    }
}

/// The rounds of `radius` on the edges of `part` through `mids` and on their run-on along
/// `prisms`, whose walls were moved back there; the faces made are marked. All of them at once,
/// or where that is refused one chain after another: a round that rolls off its face beside
/// another chain is built only on its own. `false` where an edge is not found again or a round is
/// refused.
fn round_run_on(
    part: &Body,
    mids: &[[f64; 3]],
    prisms: &[Body],
    radius: f64,
    tolerance: f64,
    options: BlendOptions,
) -> Result<bool> {
    let Some(mut at) = through(part, mids, tolerance)? else {
        return Ok(false);
    };
    let chain = crate::blend::tangent_chain(part, None, &at, &[], TURN_OVER_ANGLE)?;
    for &i in &chain.members {
        if at.contains(&i) {
            continue;
        }
        let Some(mid) = point_on(part, i)? else {
            continue;
        };
        for p in prisms {
            if p.classify_point(mid)? != PointClass::Outside {
                at.push(i);
                break;
            }
        }
    }
    let note = crate::session::note();
    if round(part, &at, radius, options)? {
        return Ok(true);
    }
    // the chains, each by the points of its edges: a round changes the edges' places
    let mut chains: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut left = at;
    while let Some(&start) = left.first() {
        let members =
            crate::blend::tangent_chain(part, None, &[start], &[], TURN_OVER_ANGLE)?.members;
        let mut points = Vec::new();
        for &i in left.iter().filter(|&&i| i == start || members.contains(&i)) {
            match point_on(part, i)? {
                Some(p) => points.push(p),
                None => return Ok(false),
            }
        }
        left.retain(|i| *i != start && !members.contains(i));
        chains.push(points);
    }
    if chains.len() < 2 {
        return Ok(false);
    }
    crate::session::note_back(note);
    for points in &chains {
        let Some(at) = through(part, points, tolerance)? else {
            return Ok(false);
        };
        if !round(part, &at, radius, options)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The convex rounds of `radius` on the edges at `edges` of `body` (through `order`), built as
/// the module says, the walls moved back by each of [`BACK`] in turn until one builds. `body`
/// takes the result; the faces the rounds made, by index in its face list. `None`, `body`
/// untouched, where the kernel plans no such corner or none builds.
///
/// # Errors
/// The rounds' cancellation, the session running out of fuel, the kernel's errors reading the
/// selection, and [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn turn_past_flat(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radius: f64,
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let picked = with_body("turn_past_flat", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::new();
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok::<_, Error>(None)),
            }
        }
        let mut points = Vec::new();
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => points.push(p),
                None => return Ok(Ok(None)),
            }
        }
        Ok(Ok(Some((picked, points))))
    })??;
    let Some((picked, points)) = picked else {
        return Ok(None);
    };
    for back in BACK {
        let planned = with_body("turn_past_flat", &snapshot, |k, b| {
            plan(k, b, &picked, radius, back)
        })?;
        let Some(turned) = planned else {
            return Ok(None);
        };
        let (out, made) = match build(&snapshot, &turned, &points, radius, options) {
            Ok(Some(built)) => built,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => continue,
        };
        if !body.take_from_unchanged(&out, seen) {
            return Err(Error::ChangedMeanwhile);
        }
        return Ok(Some(made));
    }
    Ok(None)
}

/// The steps of `turned` on a copy of `part`, whose picked edges have the points `picked` on
/// them, and the faces the rounds made, by index: `None` where a step is refused, or the joined
/// body keeps a picked edge or a moved wall.
fn build(
    part: &Body,
    turned: &Turned,
    picked: &[[f64; 3]],
    radius: f64,
    options: BlendOptions,
) -> Result<Option<(Body, Vec<usize>)>> {
    let expect = with_body("turn_past_flat", part, |k, b| {
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(expect))
    })??;
    let mut out: Option<Body> = None;
    let [one, other] = &turned.walls;
    for (rounded, moved) in [(one, other), (other, one)] {
        let mut moved_back = part.copy()?;
        let mut prisms = Vec::new();
        for slab in &moved.slabs {
            let tool = prism(turned, slab)?;
            prisms.push(tool.copy()?);
            let Some(cut) = crate::boolean::boolean(moved_back, tool, BooleanOp::Subtract)? else {
                return Ok(None);
            };
            moved_back = cut;
        }
        let own: Vec<[f64; 3]> = rounded
            .edges
            .iter()
            .filter_map(|&i| picked.get(i).copied())
            .collect();
        if !round_run_on(
            &moved_back,
            &own,
            &prisms,
            radius,
            turned.tolerance,
            options,
        )? {
            return Ok(None);
        }
        out = match out {
            None => Some(moved_back),
            Some(first) => crate::boolean::boolean(first, moved_back, BooleanOp::Union)?,
        };
    }
    let Some(out) = out else {
        return Ok(None);
    };
    // every picked edge is gone, and no wall stays where it was moved to
    for class in out.classify_points(picked)? {
        if class? != PointClass::Outside {
            return Ok(None);
        }
    }
    let whole = with_body("turn_past_flat", &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        for f in b.face_list().to_vec() {
            if b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == MOVED_ID)
            {
                return Ok(Ok(false));
            }
        }
        Ok(Ok(true))
    })??;
    if !whole {
        return Ok(None);
    }
    let made = take_step_end_faces(&out)?;
    if made.is_empty() {
        return Ok(None);
    }
    Ok(Some((out, made)))
}
