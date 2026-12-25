//! Not upstream (tangency-labs/solidcraft#38749): the chamfer of a slanted flat face's rim round a
//! hole (or a boss) whose two ends run into each other under the short arc a third face leaves of
//! the wall's end, which the blend executives refuse as larger than its faces allow. The kernel
//! decides where the rim is one, and lays out the ring the whole rim is chamfered on
//! ([`solidcore::blend::rim_round`]); this builds the ring, chamfers it, and takes off the part
//! what the chamfer took off the ring.

use solidcore::blend::rim_round::{plan, On, RimRound};
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::EntityRef;

use super::apex_cone::Sizes;
use super::{
    blend_expect, chamfer_sides_once, done, first_faces, run_out_mark, solids_and_shells,
    without_run_out_marks, Along, InTurn, RunOutMade, RUN_OUT_MADE_ID,
};
use crate::body::{make_box, Body, Contract, FinishJudge};
use crate::boolean::boolean;
use crate::session::with_body;
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, ChamferSecond, Error, Result};

/// The ring the whole of `rim` is chamfered on for the distances `on` along the plane and along
/// the wall.
///
/// # Errors
/// The kernel's errors from the turn, the box and the cut.
fn ring(rim: &RimRound, on: [f64; 2]) -> Result<Option<Body>> {
    let Some(ring) = rim.ring(on) else {
        return Ok(None);
    };
    let corners = ring.section.map(|p| [p.x, p.y, p.z]);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    let (o, n) = (rim.centre, rim.axis);
    let whole = revolve(
        &sides,
        [o.x, o.y, o.z],
        [n.x, n.y, n.z],
        std::f64::consts::TAU,
        true,
    )?;
    let above = make_box([0.0; 3], ring.above)?;
    above.transform(&ring.frame)?;
    boolean(whole, above, BooleanOp::Subtract)
}

/// What the chamfer of the whole of `rim` takes off its ring, `on` its distances along the plane
/// and along the wall, its own face marked ([`RunOutMade`]).
///
/// # Errors
/// The kernel's errors from the ring and the booleans; the refusals of the ring's chamfer.
fn taken(rim: &RimRound, on: [f64; 2]) -> Result<Option<Body>> {
    let Some(ring) = ring(rim, on)? else {
        return Ok(None);
    };
    let left = ring.copy()?;
    let edges = with_body("rim_round", &left, |k, b| {
        Ok(Ok::<_, Error>(rim.edges_on(k, b)?))
    })??;
    if edges.is_empty() {
        return Ok(None);
    }
    let (edges, planes): (Vec<usize>, Vec<usize>) = edges.into_iter().unzip();
    let [on_plane, on_wall] = on;
    chamfer_sides_once(
        &left,
        None,
        &edges,
        Along::Faces(&planes),
        on_plane,
        ChamferSecond::Distance(on_wall),
        Contract::Closed,
        InTurn::Yes,
    )?;
    let Some(taken) = boolean(ring, left, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    let marked = with_body("rim_round", &taken, |k, b| {
        let mut marked = false;
        for f in b.face_list().to_vec() {
            if rim.on(k, b, f)?.is_none() {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, RunOutMade),
                )?;
                marked = true;
            }
        }
        Ok(Ok::<_, Error>(marked))
    })??;
    Ok(marked.then_some(taken))
}

/// The largest equal distance [`chamfer_round_the_rim`] tries on `body`'s edges `edges` (through
/// `order`): `None` where the rim is a hole's, or there is no plan.
///
/// # Errors
/// The kernel's errors from the copy and the plan.
pub(super) fn widest_equal(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
) -> Result<Option<f64>> {
    let (snapshot, order, _) = body.copy_counted_with_order(order)?;
    with_body("rim_round", &snapshot, |k, b| {
        let picked: Option<Vec<_>> = edges.iter().map(|&i| order.edges.get(i).copied()).collect();
        let Some(picked) = picked.filter(|p| p.iter().all(|e| b.edge_list().contains(e))) else {
            return Ok(Ok(None));
        };
        let rim = plan(k, b, &picked)?;
        Ok(Ok::<_, Error>(rim.and_then(|rim| rim.widest_equal())))
    })?
}

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) of
/// `sizes`, as what the chamfer of the whole rim they lie on takes off ([`plan`]). The faces made
/// are returned by index in `body`'s native face list. `None`, `body` untouched, where that is
/// not the chamfer asked for: there is no plan; the rim is too sharp somewhere to hold both
/// distances ([`RimRound::held_all_round`]), or the boss too thin for them
/// ([`RimRound::has_room`]); the ring's chamfer takes two separate pieces off
/// the part, or none; the part has material standing past an end of the rim, which the chamfer
/// would run in under ([`RimRound::turned_over`]); the part comes apart, or a hollow in it opens.
///
/// # Errors
/// The kernel's errors from the reads, the ring and the booleans; the refusals of the ring's
/// chamfer; the contract's refusals; [`Error::ChangedMeanwhile`] where another call changed
/// `body` while the chamfer was built.
pub(super) fn chamfer_round_the_rim(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
    contract: Contract,
    judge: Option<FinishJudge>,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("rim_round", &snapshot, |k, b| {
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
        let Some(rim) = plan(k, b, &picked)? else {
            return Ok(Ok(None));
        };
        let on = match sizes {
            Sizes::Equal(d) => [d, d],
            Sizes::Sides {
                along,
                distance,
                second: ChamferSecond::Distance(second),
            } => {
                let Some(faces) = first_faces(k, b, copied_order.as_ref(), &picked, along)? else {
                    return Ok(Ok(None));
                };
                let mut sides = Vec::with_capacity(faces.len());
                for f in faces {
                    sides.push(rim.on(k, b, f)?.map(|(on, _)| on));
                }
                // one side for every edge's first distance
                if sides.iter().all(|&s| s == Some(On::Plane)) {
                    [distance, second]
                } else if sides.iter().all(|&s| s == Some(On::Wall)) {
                    [second, distance]
                } else {
                    return Ok(Ok(None));
                }
            }
            Sizes::Sides { .. } => return Ok(Ok(None)),
        };
        if !rim.held_all_round(on) || !rim.has_room(on) {
            return Ok(Ok(None));
        }
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        let turned_over = rim.turned_over(k, b)?;
        Ok(Ok::<_, Error>(Some((rim, on, expect, turned_over))))
    })??;
    let Some((rim, on, expect, turned_over)) = planned else {
        return Ok(None);
    };
    let Some(taken) = taken(&rim, on)? else {
        return Ok(None);
    };
    match boolean(snapshot.copy()?, taken.copy()?, BooleanOp::Intersect)? {
        Some(within) if solids_and_shells(&within)?.0 == 1 => {}
        _ => return Ok(None),
    }
    let whole = solids_and_shells(&snapshot)?;
    let Some(out) = boolean(snapshot, taken, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    if solids_and_shells(&out)? != whole {
        return Ok(None);
    }
    let made = with_body("rim_round", &out, |k, b| {
        if rim.turned_over(k, b)? != turned_over {
            return Ok(Ok(None));
        }
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        let faces = b.face_list().iter().copied().enumerate();
        let made: Vec<usize> = faces
            .filter(|&(_, f)| run_out_mark(b, f).is_some())
            .map(|(i, _)| i)
            .collect();
        without_run_out_marks(b)?;
        Ok(Ok::<_, Error>(Some(made)))
    })??;
    let Some(made) = made.filter(|made| !made.is_empty()) else {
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
    use crate::blend::{blend, chamfer_sides_facing, Blend, Corners};
    use crate::body::make_cylinder;

    const HALF: f64 = std::f64::consts::FRAC_1_SQRT_2;
    /// The hole's or boss's radius: its rim on the plane `z = x` runs from -2 to 2 up.
    const RADIUS: f64 = 2.0;
    /// Where the top is cut, 0.3 under the rim's highest point.
    const TOP: f64 = 1.7;

    fn cut(a: Body, b: Body, op: BooleanOp) -> Body {
        boolean(a, b, op).unwrap().unwrap()
    }

    /// A block 20 square from 20 below the origin, under the plane `z = x`.
    fn slanted() -> Body {
        let above = make_box([-40.0, -40.0, 0.0], [80.0, 80.0, 40.0]).unwrap();
        above
            .transform(&[
                [HALF, 0.0, HALF, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [-HALF, 0.0, HALF, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
        let block = make_box([-10.0, -10.0, -20.0], [20.0, 20.0, 40.0]).unwrap();
        cut(block, above, BooleanOp::Subtract)
    }

    /// `body` drilled through, or cut to a round boss.
    fn round(body: Body, hole: bool) -> Body {
        let cylinder = make_cylinder([0.0, 0.0, -30.0], RADIUS, 60.0).unwrap();
        let op = if hole {
            BooleanOp::Subtract
        } else {
            BooleanOp::Intersect
        };
        cut(body, cylinder, op)
    }

    /// `body` without what is above [`TOP`].
    fn topped(body: Body) -> Body {
        let above = make_box([-40.0, -40.0, TOP], [80.0, 80.0, 40.0]).unwrap();
        cut(body, above, BooleanOp::Subtract)
    }

    /// The rim's lowest edge.
    fn rim(body: &Body) -> Vec<usize> {
        // off the lowest point itself, where a seam may lie
        let (x, y) = (-1.6, 1.2);
        crate::pick::edges(body, &[[x, y, x]], 1e-3)
            .unwrap()
            .unwrap()
    }

    fn volume(body: &Body) -> f64 {
        body.volume(1e-9).unwrap()
    }

    /// The top cut before the chamfer or after it: the same part. Before it, the chamfer's two
    /// ends run into each other under the top's arc; after it, the chamfer had no ends.
    #[test]
    fn a_rim_cut_short_is_chamfered_as_the_whole_rim() {
        let chamfer = |b: &Body, equal: bool| {
            if equal {
                blend(b, Blend::Chamfer, &rim(b), &[0.6], &[], Corners::Filled).unwrap();
            } else {
                let second = ChamferSecond::Distance(0.7);
                chamfer_sides_facing(b, &rim(b), 0.6, second, [0.0, 0.0, 1.0]).unwrap();
            }
        };
        for hole in [true, false] {
            for equal in [true, false] {
                let whole = round(slanted(), hole);
                chamfer(&whole, equal);
                let want = topped(whole);
                let got = topped(round(slanted(), hole));
                let before = volume(&got);
                chamfer(&got, equal);
                let (took, want) = (before - volume(&got), before - volume(&want));
                assert!(
                    want > 0.5 && (took - want).abs() < 1e-4 * want,
                    "hole {hole}, equal {equal}: took {took}, not {want}"
                );
            }
        }
    }

    /// Where the chamfer going on round would not be the one asked for, it is not made: under a
    /// wall that stands past the rim's ends, or along another piece of the rim, not picked.
    #[test]
    fn a_rim_that_ends_on_a_wall_or_goes_on_unpicked_is_left() {
        let wall = make_box([TOP, -10.0, -20.0], [10.0 - TOP, 20.0, 30.0]).unwrap();
        let walled = round(cut(slanted(), wall, BooleanOp::Union), true);
        let groove = make_box([0.7, -40.0, -5.0], [0.3, 80.0, 40.0]).unwrap();
        let split = cut(round(slanted(), true), groove, BooleanOp::Subtract);
        // one the chamfer would run on under, in one piece
        let groove = make_box([0.7, -40.0, 0.5], [0.3, 80.0, 40.0]).unwrap();
        let notched = cut(round(slanted(), true), groove, BooleanOp::Subtract);
        for (what, body) in [("wall", walled), ("groove", split), ("notch", notched)] {
            left(what, &body, Sizes::Equal(0.6));
        }
    }

    /// Two distances so far apart that no chamfer holds them where the rim is sharpest: 45 degrees
    /// at the boss's highest point, which the top takes off, and `cos 45` is more than their ratio.
    /// The whole rim's chamfer has one offset then and comes out twice too large: not taken.
    #[test]
    fn a_rim_whose_chamfer_is_not_held_all_round_is_left() {
        let boss = topped(round(slanted(), false));
        let sizes = Sizes::Sides {
            along: Along::Facing([0.0, 0.0, 1.0]),
            distance: 0.35,
            second: ChamferSecond::Distance(0.6),
        };
        left("boss", &boss, sizes);
    }

    /// `body`'s rim is not chamfered as a whole one.
    fn left(what: &str, body: &Body, sizes: Sizes<'_>) {
        let before = volume(body);
        let picked = rim(body);
        let made = chamfer_round_the_rim(body, None, &picked, sizes, Contract::Closed, None);
        assert!(matches!(made, Ok(None)), "{what}: {made:?}");
        assert_eq!(volume(body).to_bits(), before.to_bits(), "{what}");
    }
}
