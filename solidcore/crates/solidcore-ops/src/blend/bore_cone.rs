//! Not upstream: a chamfer of the rim where a bore meets a ball, either running down the bore
//! its whole length (brep-bench `chamfer/bored-ball-rim-chamfered-through-its-bore`) or stopping
//! partway along the bore where the blend executives cannot hold it by offsets (`solidcraft#42464`).
//! It is built as the cut by the chamfer's cone from its foot on the bore to its foot on the
//! ball. The kernel decides where that applies and lays out the cone's section
//! ([`solidcore::blend::bore_cone`]); this turns the section about the axis, checks that the
//! part's material within it is the chamfer's alone, and cuts it.

use solidcore::blend::bore_cone::{
    between_a_bore_and_a_ball, plan, rim_chamfer_estimate_of, BoreCone, BoreSizes,
};
use solidcore::topology::{Brep, EdgeId};

use super::{blend_expect, done, first_faces, Along};
use crate::body::{Body, Contract, Expect};
use crate::boolean::boolean;
use crate::session::{read_body, with_body};
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, ChamferSecond, Error, FitKind, Result, RoomReason};

/// The sizes a chamfer was asked by.
#[derive(Clone, Copy)]
pub(super) enum Sizes<'a> {
    /// One distance along both faces of every edge.
    Equal(f64),
    /// The first distance along the face `along` names, the second size as given.
    Sides {
        along: Along<'a>,
        distance: f64,
        second: ChamferSecond,
    },
}

/// Which bore-cone plans a call accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    /// Whole-bore chamfers and partial-bore chamfers whose section has no offsets: tried before
    /// the blend executives, which cannot hold them.
    WholeOrUnheld,
    /// Partial-bore chamfers whose section has offsets: tried only after the blend executives
    /// refuse them.
    HeldPartial,
}

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) of
/// `sizes`, as the cut by its cone ([`BoreCone`]) where the geometry is that construction's
/// ([`plan`]) and matches `when`. `None`, `body` untouched, where it does not apply.
///
/// # Errors
/// Once the plan applies, `body` untouched: [`Error::TooLarge`] (no size named, why
/// [`RoomReason::RunsIntoMaterial`], at the chamfer's foot) where the part's material within the
/// section is not the chamfer's alone; [`Error::Unsupported`] where a boolean gives nothing or
/// the cut made no face on the cone. The kernel's errors from the plan, the revolve, the booleans
/// and the volumes; the contract's refusals; [`Error::ChangedMeanwhile`] where another call
/// changed `body` while the cut was built.
pub(super) fn chamfer_through_bore(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
    when: When,
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    // a cheap read first: the first pick between a cylinder and a sphere, so a chamfer of any
    // other edges costs no copy
    let candidate = read_body("chamfer_through_bore", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(false));
        };
        Ok(Ok::<_, Error>(between_a_bore_and_a_ball(b, &picked)?))
    })??;
    if !candidate {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("chamfer_through_bore", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let bore_sizes = match sizes {
            Sizes::Equal(d) => BoreSizes::Equal(d),
            Sizes::Sides {
                along,
                distance,
                second: ChamferSecond::Distance(second),
            } => {
                let Some(faces) = first_faces(k, b, copied_order.as_ref(), &picked, along)? else {
                    return Ok(Ok(None));
                };
                // one face for every edge's first distance (a mix is not this construction's)
                let Some((&first, rest)) = faces.split_first() else {
                    return Ok(Ok(None));
                };
                if faces.len() != picked.len() || rest.iter().any(|&f| f != first) {
                    return Ok(Ok(None));
                }
                BoreSizes::Sides {
                    first,
                    distance,
                    second,
                }
            }
            Sizes::Sides {
                along,
                distance,
                second: ChamferSecond::Angle(angle),
            } => {
                let Some(faces) = first_faces(k, b, copied_order.as_ref(), &picked, along)? else {
                    return Ok(Ok(None));
                };
                let Some((&first, rest)) = faces.split_first() else {
                    return Ok(Ok(None));
                };
                if faces.len() != picked.len() || rest.iter().any(|&f| f != first) {
                    return Ok(Ok(None));
                }
                BoreSizes::Angle {
                    first,
                    distance,
                    angle,
                }
            }
        };
        let Some(cone) = plan(k, b, &picked, bore_sizes)? else {
            return Ok(Ok(None));
        };
        let applies = match when {
            When::WholeOrUnheld => cone.whole_bore || !cone.held,
            When::HeldPartial => !cone.whole_bore && cone.held,
        };
        if !applies {
            return Ok(Ok(None));
        }
        // a valid input is held to a valid result, as every other chamfer is
        let expect = blend_expect(k, b, contract)?;
        Ok(Ok::<_, Error>(Some((cone, expect))))
    })??;
    let Some((cone, expect)) = planned else {
        return Ok(None);
    };
    cut_by_cone(body, snapshot, seen, &cone, expect, contract).map(Some)
}

/// About where the largest equal chamfer lies of `body`'s edges `edges` (through `order`), where every
/// one is the rim of a bore through a ball ([`rim_chamfer_estimate_of`]): where a search for the
/// largest size starts ([`crate::largest_that_fits_near`]). `None` for any other edges.
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn chamfer_size_estimate(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
) -> Result<Option<f64>> {
    read_body("chamfer_size_estimate", body, |_, b| {
        let Some(picked) = picked(b, &order.edges, edges) else {
            return Ok(Ok(None));
        };
        Ok(Ok::<_, Error>(rim_chamfer_estimate_of(b, &picked)?))
    })?
}

/// The cut of `snapshot` (a copy of `body`, `seen` its count when copied) by `cone`'s section
/// turned about its axis, once the part's material within it is the chamfer's alone, and `body`
/// given the result. The faces the cut made are returned.
///
/// # Errors
/// As [`chamfer_through_bore`] once its plan applies.
fn cut_by_cone(
    body: &Body,
    snapshot: Body,
    seen: u64,
    cone: &BoreCone,
    expect: Expect,
    contract: Contract,
) -> Result<Vec<usize>> {
    let cutter = tool(cone)?;
    let Some(within) = boolean(snapshot.copy()?, cutter.copy()?, BooleanOp::Intersect)? else {
        return Err(Error::Unsupported(
            "the cone of a chamfer through a bore holds none of the part",
        ));
    };
    // the material within the cutter is the chamfer's alone: its volume, and every face of it
    // on the bore, the ball or the cone
    let only_the_chamfer = cone.takes_only_the_chamfer(within.volume(1e-9)?)
        && with_body("chamfer_through_bore", &within, |_, b| {
            for &f in &b.face_list().to_vec() {
                if !cone.bounds_the_chamfer(b, f)? {
                    return Ok(Ok::<_, Error>(false));
                }
            }
            Ok(Ok(true))
        })??;
    if !only_the_chamfer {
        let p = cone.at(cone.foot);
        return Err(Error::TooLarge {
            size: 0.0,
            kind: FitKind::Distance,
            at: Some([p.x, p.y, p.z]),
            face: None,
            why: Some(RoomReason::RunsIntoMaterial),
            builds: false,
            below: None,
        });
    }
    let Some(out) = boolean(snapshot, cutter, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(
            "the cut of a chamfer through a bore leaves none of the part",
        ));
    };
    let made: Vec<usize> = with_body("chamfer_through_bore", &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(cone.cone_faces(b)?))
    })??;
    if made.is_empty() {
        return Err(Error::Unsupported(
            "the cut of a chamfer through a bore made no face on its cone",
        ));
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(made)
}

/// The edges of `b` at the indices `edges` of `edge_order`; `None` where an index is past it,
/// names an edge `b` does not hold, or repeats one.
fn picked(b: &Brep, edge_order: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    let mut picked = Vec::with_capacity(edges.len());
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) && !picked.contains(&e) => picked.push(e),
            _ => return None,
        }
    }
    Some(picked)
}

/// The cone's section turned a whole turn about its axis.
///
/// # Errors
/// The kernel's errors from the revolve.
fn tool(cone: &BoreCone) -> Result<Body> {
    let points: Vec<[f64; 3]> = cone
        .section
        .iter()
        .map(|&p| {
            let q = cone.at(p);
            [q.x, q.y, q.z]
        })
        .collect();
    let mut sides = Vec::with_capacity(points.len());
    for (i, &start) in points.iter().enumerate() {
        let Some(&end) = points.get((i + 1) % points.len()) else {
            continue;
        };
        sides.push(Curve::Line { start, end });
    }
    let (o, n) = (cone.centre, cone.axis);
    revolve(
        &sides,
        [o.x, o.y, o.z],
        [n.x, n.y, n.z],
        std::f64::consts::TAU,
        true,
    )
}
