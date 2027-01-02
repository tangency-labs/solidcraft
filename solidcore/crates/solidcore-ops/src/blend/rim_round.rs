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
use crate::body::{make_box, Body, Contract, Expect, FinishJudge};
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
        None,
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
                    Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, RunOutMade(None)),
                )?;
                marked = true;
            }
        }
        Ok(Ok::<_, Error>(marked))
    })??;
    Ok(marked.then_some(taken))
}

/// `part` less what the chamfer of the whole of `rim` takes off its ring, with the faces made by
/// index in the result's native face list. `None` where that is not the chamfer asked for
/// ([`chamfer_round_the_rim`]).
///
/// # Errors
/// The kernel's errors from the ring and the booleans; the refusals of the ring's chamfer; the
/// contract's refusals.
fn cut_round(
    part: &Body,
    rim: &RimRound,
    on: [f64; 2],
    expect: Expect,
    contract: Contract,
    turned_over: usize,
) -> Result<Option<(Body, Vec<usize>)>> {
    let Some(taken) = taken(rim, on)? else {
        return Ok(None);
    };
    match boolean(part.copy()?, taken.copy()?, BooleanOp::Intersect)? {
        Some(within) if solids_and_shells(&within)?.0 == 1 => {}
        _ => return Ok(None),
    }
    let whole = solids_and_shells(part)?;
    let Some(out) = boolean(part.copy()?, taken, BooleanOp::Subtract)? else {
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
    Ok(made.filter(|made| !made.is_empty()).map(|made| (out, made)))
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
/// The ring's seam goes where the part has none of the rim. Where the chamfer's two ends only just
/// meet, they meet there, and what the chamfer keeps of the seam is a point or an edge too short to
/// be one. So where the part made with it fails, it is made once more with the seam across, in the
/// middle of the picked pieces ([`RimRound::seam_across`]).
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
        if !rim.held_all_round(on) {
            return Ok(Ok(None));
        }
        if super::rim_chamfers() == super::RimChamfers::Asked {
            super::RIM_SCALES.with(|c| c.set(rim.widest_scales(on)));
            return Ok(Ok(None));
        }
        if !rim.has_room(on) {
            return Ok(Ok(None));
        }
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        let turned_over = rim.turned_over(k, b)?;
        Ok(Ok::<_, Error>(Some((rim, on, expect, turned_over))))
    })??;
    let Some((rim, on, expect, turned_over)) = planned else {
        return Ok(None);
    };
    let build = |rim: &RimRound| cut_round(&snapshot, rim, on, expect, contract, turned_over);
    let first = build(&rim);
    let ends = |e: &Error| matches!(e, Error::Cancelled | Error::OutOfFuel { .. });
    let made = match first {
        Err(e) if !ends(&e) => match build(&rim.seam_across()) {
            Err(again) if ends(&again) => return Err(again),
            Ok(Some(made)) => Ok(Some(made)),
            Ok(None) | Err(_) => Err(e),
        },
        first => first,
    };
    let Some((out, made)) = made? else {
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

    /// The rim of a round recess, radius 3 at x = ±11.5, y = 0.6, 1 deep in a plate's top z = 10,
    /// that runs into the chamfer of 1 round a pocket 16 by 10, its corners sharp or rounded by
    /// `corner`. The chamfer of `d` on the recess's rim takes what the plate has inside its cone:
    /// at `rho` from the recess's axis, from `10 - (3 + d - rho)` up to the top, or up to the
    /// pocket's chamfer, which lies at `9 + q` where `q < 1` is the distance to the pocket's
    /// outline; over the pocket itself, 5 deep, it has nothing there. Integrated over the ring in plan by the midpoint rule, without the kernel.
    #[allow(clippy::disallowed_methods)] // the test's own integral, apart from the kernel
    fn recess_takes(d: f64, corner: f64) -> f64 {
        let (turns, steps) = (3000, 100);
        let mut sum = 0.0;
        for i in 0..turns {
            let t = std::f64::consts::TAU * (f64::from(i) + 0.5) / f64::from(turns);
            for j in 0..steps {
                let rho = 3.0 + d * (f64::from(j) + 0.5) / f64::from(steps);
                let (x, y) = (11.5 + rho * t.cos(), (0.6 + rho * t.sin()).abs());
                // a sharp corner is mitred: the larger of the distances to its two sides
                let q = if x > 8.0 - corner && y > 5.0 - corner && corner > 0.0 {
                    (x - (8.0 - corner)).hypot(y - (5.0 - corner)) - corner
                } else {
                    (x - 8.0).max(y - 5.0)
                };
                let top = if q < 0.0 { -5.0 } else { q.min(1.0) - 1.0 };
                sum += (top + 3.0 + d - rho).max(0.0) * rho;
            }
        }
        sum * std::f64::consts::TAU / f64::from(turns) * d / f64::from(steps)
    }

    /// The chamfer's ends stop on the pocket's chamfer up to 0.5, meet there, and from there on
    /// the chamfer goes on round. With rounded corners an end runs from the flat part of the
    /// pocket's chamfer onto its round corner from 0.466 up. At 0.5001 the two ends have only
    /// just met. The plate and its mirror image come out the same.
    #[test]
    #[allow(clippy::disallowed_methods)] // where the picked points lie on the rim
    fn a_recess_rim_that_ends_on_a_chamfer_is_chamfered_on_both_sides() {
        let at = |b: &Body, points: &[[f64; 3]]| crate::pick::edges(b, points, 1e-3).unwrap();
        for corner in [0.0, 2.0] {
            for side in [-1.0, 1.0] {
                let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 10.0]).unwrap();
                let pocket = make_box([-8.0, -5.0, 5.0], [16.0, 10.0, 10.0]).unwrap();
                let plate = cut(block, pocket, BooleanOp::Subtract);
                let corners = [[8.0, 5.0], [8.0, -5.0], [-8.0, 5.0], [-8.0, -5.0]];
                let mut rim = vec![
                    [0.0, 5.0, 10.0],
                    [0.0, -5.0, 10.0],
                    [8.0, 0.0, 10.0],
                    [-8.0, 0.0, 10.0],
                ];
                if corner > 0.0 {
                    let upright = at(&plate, &corners.map(|[x, y]| [x, y, 7.5])).unwrap();
                    blend(
                        &plate,
                        Blend::Round,
                        &upright,
                        &[corner],
                        &[],
                        Corners::Filled,
                    )
                    .unwrap();
                    let back = corner * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
                    rim.extend(corners.map(|[x, y]: [f64; 2]| {
                        [x - back * x.signum(), y - back * y.signum(), 10.0]
                    }));
                }
                let recess = make_cylinder([side * 11.5, 0.6, 9.0], 3.0, 2.0).unwrap();
                let plate = cut(plate, recess, BooleanOp::Subtract);
                let first = at(&plate, &rim).unwrap();
                blend(&plate, Blend::Chamfer, &first, &[1.0], &[], Corners::Filled).unwrap();
                let before = volume(&plate);
                for d in [0.4, 0.47, 0.5, 0.5001, 0.7, 0.95] {
                    let part = plate.copy().unwrap();
                    let mut picked = Vec::new();
                    for up in [-2.8, 2.8] {
                        let x = 11.5 + (9.0_f64 - up * up).sqrt();
                        let found = at(&part, &[[side * x, 0.6 + up, 10.0]]).unwrap();
                        for e in found {
                            if !picked.contains(&e) {
                                picked.push(e);
                            }
                        }
                    }
                    let what = format!("corner {corner}, side {side}, {d}");
                    if let Err(e) =
                        blend(&part, Blend::Chamfer, &picked, &[d], &[], Corners::Filled)
                    {
                        panic!("{what}: {e:?}");
                    }
                    let (took, want) = (before - volume(&part), recess_takes(d, corner));
                    assert!(
                        (took - want).abs() < 2e-4 * want,
                        "{what}: took {took}, not {want}"
                    );
                    // the sizes only built round the whole rim, with no seam left across it
                    if side < 0.0 && corner == 0.0 && d >= 0.5 {
                        let [faces, more] = [&plate, &part].map(|b| b.counts().unwrap()[0]);
                        assert_eq!(more, faces + 1, "{what}: the chamfer is one face");
                    }
                }
            }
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
