//! Not upstream: a chamfer that takes a ball's flat face to a point (a hemisphere's rim, or a
//! ball segment's, chamfered along its flat face by that face's radius), which the blend
//! executives refuse at its corner, built as the cut by the chamfer's cone with its apex at the
//! flat face's centre. The kernel decides where that applies and lays out the cone's section
//! ([`solidcore::blend::apex_cone`]); this turns the section about the axis, checks that the
//! part's material within it is the chamfer's alone, and cuts it.

use solidcore::blend::apex_cone::{flat_face, plan, ApexCone, DownTheBall};
use solidcore::blend::chamfer_side::faces_along;
use solidcore::topology::{Brep, EdgeId};
use solidcore::Vec3;

use super::{blend_expect, done, first_faces, Along};
use crate::body::{Body, Contract, Expect, FinishJudge};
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

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) of
/// `sizes`, as the cut by its cone ([`ApexCone`]), where the geometry is that construction's: the
/// edges are a ball's flat face's whole rim and the chamfer's size along that face is its radius
/// ([`plan`]). The executives refuse every such chamfer, so where the plan applies it is the one
/// construction tried. The faces the cut made (those on the cone) are returned by index in
/// `body`'s native face list. `None`, `body` untouched, where the construction does not apply.
///
/// # Errors
/// Once the plan applies, `body` untouched: [`Error::TooLarge`] (no size named, why
/// [`RoomReason::RunsIntoMaterial`], at the chamfer's foot) where the part's material within the
/// section is not the chamfer's alone (the ball's face ends before the foot, or something stands
/// over the flat face); [`Error::Unsupported`] where a boolean gives nothing or the cut made no
/// face on the cone. The kernel's errors from the plan, the revolve, the booleans and the
/// volumes; the contract's refusals; [`Error::ChangedMeanwhile`] where another call changed
/// `body` while the cut was built.
pub(super) fn chamfer_to_apex(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
    contract: Contract,
    judge: Option<FinishJudge>,
) -> Result<Option<Vec<usize>>> {
    // a cheap read first: the picks are a planar face's one loop, so a chamfer of any other
    // edges costs no copy
    let candidate = read_body("chamfer_to_apex", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(false));
        };
        Ok(Ok::<_, Error>(flat_face(b, &picked)?.is_some()))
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
    let planned = with_body("chamfer_to_apex", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let Some((flat, _)) = flat_face(b, &picked)? else {
            return Ok(Ok(None));
        };
        let (on_flat, down) = match sizes {
            Sizes::Equal(d) => (d, DownTheBall::Distance(d)),
            Sizes::Sides {
                along,
                distance,
                second,
            } => {
                let Some(faces) = first_faces(k, b, copied_order.as_ref(), &picked, along)? else {
                    return Ok(Ok(None));
                };
                // a named first face that is not one of its edge's faces is the executive's to
                // refuse (ChamferFaceNotOfEdge), as on main
                if faces.len() != picked.len() {
                    return Ok(Ok(None));
                }
                for (&e, &f) in picked.iter().zip(&faces) {
                    let [(f0, _), (f1, _)] = faces_along(k, b, e, Vec3::new(0.0, 0.0, 1.0))?;
                    if f != f0 && f != f1 {
                        return Ok(Ok(None));
                    }
                }
                let on = faces.iter().filter(|&&f| f == flat).count();
                match second {
                    // every first distance along the flat face, or every one down the ball
                    ChamferSecond::Distance(d) if on == faces.len() => {
                        (distance, DownTheBall::Distance(d))
                    }
                    ChamferSecond::Distance(d) if on == 0 => (d, DownTheBall::Distance(distance)),
                    // the angle is to the first face: the flat one
                    ChamferSecond::Angle(a) if on == faces.len() => {
                        (distance, DownTheBall::Angle(a))
                    }
                    _ => return Ok(Ok(None)),
                }
            }
        };
        let Some(cone) = plan(k, b, &picked, on_flat, down)? else {
            return Ok(Ok(None));
        };
        // a valid input is held to a valid result, as every other chamfer is
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        Ok(Ok::<_, Error>(Some((cone, expect))))
    })??;
    let Some((cone, expect)) = planned else {
        return Ok(None);
    };
    cut_by_cone(body, snapshot, seen, &cone, expect, contract).map(Some)
}

/// The cut of `snapshot` (a copy of `body`, `seen` its count when copied) by `cone`'s section
/// turned about its axis, once the part's material within it is the chamfer's alone, and `body`
/// given the result. The faces the cut made are returned.
///
/// # Errors
/// As [`chamfer_to_apex`] once its plan applies.
fn cut_by_cone(
    body: &Body,
    snapshot: Body,
    seen: u64,
    cone: &ApexCone,
    expect: Expect,
    contract: Contract,
) -> Result<Vec<usize>> {
    let cutter = tool(cone)?;
    let Some(within) = boolean(snapshot.copy()?, cutter.copy()?, BooleanOp::Intersect)? else {
        return Err(Error::Unsupported(
            "the cone of a chamfer to a flat face's centre holds none of the part",
        ));
    };
    // the material within the cutter is the chamfer's alone: its volume, and every face of it
    // on the flat face's plane, the ball or the cone (another face bounds other material, which
    // could make the volume up by coincidence)
    let only_the_chamfer = cone.takes_only_the_chamfer(within.volume(1e-9)?)
        && with_body("chamfer_to_apex", &within, |_, b| {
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
            "the cut of a chamfer to a flat face's centre leaves none of the part",
        ));
    };
    let made: Vec<usize> = with_body("chamfer_to_apex", &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(cone.cone_faces(b)?))
    })??;
    if made.is_empty() {
        return Err(Error::Unsupported(
            "the cut of a chamfer to a flat face's centre made no face on its cone",
        ));
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(made)
}

/// The edges of `b` at the indices `edges` of `edge_order`; `None` where an index is past it,
/// names an edge `b` does not hold, or repeats one (refused as such by the blend).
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

/// The cone's section turned a whole turn about its axis: the region the chamfer takes off,
/// with its margins in the air.
///
/// # Errors
/// The kernel's errors from the revolve.
fn tool(cone: &ApexCone) -> Result<Body> {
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
