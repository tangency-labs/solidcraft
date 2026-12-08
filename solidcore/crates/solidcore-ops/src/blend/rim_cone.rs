//! Not upstream (tangency-labs/solidcraft#12993): the equal chamfer of a bore's rim (or a
//! boss's) that a thread's groove crosses, which the blend executives refuse where the flat
//! face narrows to a point beside the groove, built as the cut by the chamfer's cone. The
//! kernel decides where that applies and lays out the cone's section
//! ([`solidcore::blend::rim_cone`]); this turns the section about the axis, checks that the
//! part's material within it is the ring the chamfer takes off the bore as it was before it
//! was threaded and nothing else, and cuts it.

use solidcore::blend::rim_cone::{crosses_a_screw_wall, plan, RimCone};
use solidcore::topology::{Brep, EdgeId};

use super::done;
use crate::body::{Body, Contract, Expect, Proof};
use crate::boolean::boolean;
use crate::session::{read_body, with_body};
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, Error, FitKind, Result, RoomReason};

/// The equal chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order),
/// `each` its distance on every one, as the cut by its cone ([`RimCone`]), where the geometry
/// is that construction's event: a rim a modelled thread's groove crosses ([`plan`]). The
/// blend's executives refuse every such rim (the flat face narrows to a point where the
/// groove's curves leave the crest's arc tangentially), so the event is read before they run,
/// and where it holds this is the one construction tried. A cheap read of `body`'s topology
/// ([`crosses_a_screw_wall`]) comes first, so a chamfer of any other edge costs no copy. The
/// plan, the cut and the result's checks then read one copy of `body`, taken once. The part's
/// material within the cone's section must be the ring the chamfer takes off the bore as it
/// was before it was threaded: some, no more than that ring ([`RimCone::takes_only_the_ring`]),
/// and bounded by the cone and the rim's faces alone ([`RimCone::holds_only_the_ring`]: no
/// material in the section's margins, no other face of the part where the chamfer would run
/// off the flat face). Under `contract` the result is held to what the blend's own passes hold
/// theirs to. `body` takes the result only if nothing has opened it to change since the copy
/// ([`Body::take_from_unchanged`]), and the faces the cut made (those on the cone,
/// [`RimCone::cone_faces`]) are returned by index in its native face list. `None`, `body`
/// untouched, only where the construction does not apply: the sizes differ, an index is past
/// the edge list, or there is no plan.
///
/// # Errors
/// Once the plan applies, `body` untouched: [`Error::TooLarge`] (no size named, why
/// [`RoomReason::RunsIntoMaterial`], at the middle of the crest's arc) where the material
/// within the section is not the ring's alone; [`Error::Unsupported`] where a boolean gives
/// nothing or the cut made no face on the cone. The kernel's errors from the topology read,
/// the plan, the revolve, the booleans, the volume and the faces' checks; the contract's
/// refusals; [`Error::ChangedMeanwhile`], `body` as the other call left it, where another call
/// changed `body` while the cut was built.
pub(super) fn chamfer_by_cone(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    let Some((&d, rest)) = each.split_first() else {
        return Ok(None);
    };
    if rest.iter().any(|&x| x != d) {
        return Ok(None);
    }
    let threaded = read_body("chamfer_by_cone", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(false));
        };
        Ok(Ok::<_, Error>(crosses_a_screw_wall(b, &picked)?))
    })??;
    if !threaded {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("chamfer_by_cone", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let Some(cone) = plan(k, b, &picked, d)? else {
            return Ok(Ok(None));
        };
        let expect = Expect::under(k, b, Proof::default(), contract)?;
        Ok(Ok::<_, Error>(Some((cone, expect))))
    })??;
    let Some((cone, expect)) = planned else {
        return Ok(None);
    };
    // from here the plan applies: this is the rim's one construction, and where it does not
    // build that is the answer, refused or failed with its own reason
    let cutter = tool(&cone)?;
    let Some(within) = boolean(snapshot.copy()?, cutter.copy()?, BooleanOp::Intersect)? else {
        return Err(Error::Unsupported(
            "the cone of a threaded rim's chamfer holds none of the part",
        ));
    };
    let alone = cone.takes_only_the_ring(within.volume(1e-8)?)
        && read_body("chamfer_by_cone", &within, |_, b| {
            Ok(Ok::<_, Error>(cone.holds_only_the_ring(b)?))
        })??;
    if !alone {
        let p = cone.at([cone.radius, 0.0]);
        return Err(Error::TooLarge {
            size: 0.0,
            kind: FitKind::Distance,
            at: Some([p.x, p.y, p.z]),
            face: None,
            why: Some(RoomReason::RunsIntoMaterial),
            builds: false,
        });
    }
    let Some(out) = boolean(snapshot, cutter, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(
            "the cut of a threaded rim's chamfer leaves none of the part",
        ));
    };
    let made: Vec<usize> = with_body("chamfer_by_cone", &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(cone.cone_faces(b)?))
    })??;
    if made.is_empty() {
        return Err(Error::Unsupported(
            "the cut of a threaded rim's chamfer made no face on its cone",
        ));
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// The edges of `b` at the indices `edges` of `edge_order`; `None` where an index is past it or
/// names an edge `b` does not hold.
fn picked(b: &Brep, edge_order: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    let mut picked = Vec::with_capacity(edges.len());
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return None,
        }
    }
    Some(picked)
}

/// The cone's section turned a whole turn about its axis: the ring the cut takes off, with its
/// margins in the air.
///
/// # Errors
/// The kernel's errors from the revolve.
fn tool(cone: &RimCone) -> Result<Body> {
    let [a, b, c] = cone.section.map(|p| {
        let q = cone.at(p);
        [q.x, q.y, q.z]
    });
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let (o, n) = (cone.centre, cone.axis);
    revolve(
        &[line(a, b), line(b, c), line(c, a)],
        [o.x, o.y, o.z],
        [n.x, n.y, n.z],
        std::f64::consts::TAU,
        true,
    )
}
