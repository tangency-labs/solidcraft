//! Not upstream (tangency-labs/solidcraft#38749): the chamfer of a slanted flat face's rim round a
//! hole (or a boss) whose two ends run into each other under the short arc a third face leaves of
//! the wall's end, which the blend executives refuse as larger than its faces allow. The kernel
//! decides where the rim is one, and lays out the ring the whole rim is chamfered on
//! ([`solidcore::blend::rim_round`]); this builds the ring, chamfers it, and takes off the part
//! what the chamfer took off the ring. Where two axial slices split a boss's rim, the tool is
//! trimmed to leave the unpicked arc sharp.

use solidcore::blend::rim_round::{plan, On, RimRound, Room};
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::EntityRef;

use super::apex_cone::Sizes;
use super::{
    blend_expect, chamfer_sides_once, done, edge_point, first_faces, run_out_mark,
    solids_and_shells, stops_the_work, without_run_out_marks, Along, InTurn, RimChamfers,
    RunOutMade, RUN_OUT_MADE_ID,
};
use crate::body::{make_box, Body, Contract, Expect, FinishJudge};
use crate::boolean::boolean;
use crate::session::with_body;
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, ChamferSecond, Error, FitKind, PointClass, Result, RoomReason};

/// What became of a chamfer taken round a whole rim ([`chamfer_round_the_rim`]).
pub(super) enum RimChamfer<T> {
    /// It is made.
    Made(T),
    /// It would not be the chamfer asked for, or was not asked to be tried: another may be.
    Left,
    /// It folds over itself, or is so near to it that it cannot be made: the refusal. One offset
    /// for the whole of such a rim is a chamfer of another size, so none stands in for it.
    Refused(Error),
}

impl<T> RimChamfer<T> {
    /// What was made as `f` has it.
    pub(super) fn map<U>(self, f: impl FnOnce(T) -> U) -> RimChamfer<U> {
        match self {
            RimChamfer::Made(made) => RimChamfer::Made(f(made)),
            RimChamfer::Left => RimChamfer::Left,
            RimChamfer::Refused(e) => RimChamfer::Refused(e),
        }
    }
}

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
/// and along the wall, clipped away from a reserved arc where there is one.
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
    let Some(mut taken) = boolean(ring, left, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    if let Some(([start, end], reflex)) = rim.unpicked_cuts(on_plane) {
        let a = make_box([0.0; 3], start.size)?;
        a.transform(&start.frame)?;
        let z = make_box([0.0; 3], end.size)?;
        z.transform(&end.frame)?;
        let op = if reflex {
            BooleanOp::Union
        } else {
            BooleanOp::Intersect
        };
        let Some(reserved) = boolean(a, z, op)? else {
            return Ok(None);
        };
        let Some(selected) = boolean(taken, reserved, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        taken = selected;
    } else if rim.has_unpicked() {
        return Ok(None);
    }
    Ok(Some(taken))
}

/// Mark the tool's faces made by the chamfer. The clips of a reserved arc are planar end faces.
fn mark_tool(taken: &Body, rim: &RimRound) -> Result<bool> {
    with_body("rim_round", taken, |k, b| {
        let mut marked = false;
        for f in b.face_list().to_vec() {
            let made = if rim.has_unpicked() {
                b.face(f)?
                    .surface
                    .as_ref()
                    .is_some_and(|surface| surface.procedural_blend().is_some())
            } else {
                rim.on(k, b, f)?.is_none()
            };
            if made {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, RunOutMade(None)),
                )?;
                marked = true;
            }
        }
        Ok(Ok::<_, Error>(marked))
    })?
}

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) of
/// `sizes`, as what the chamfer of the whole rim they lie on takes off ([`plan`]). The faces made
/// are returned by index in `body`'s native face list. [`RimChamfer::Refused`], `body` untouched,
/// where the edges reach the rim's bluntest place ([`RimRound::blunt`]) and the boss is too thin
/// for the distances, or so nearly that the ring's chamfer is refused ([`RimRound::room`]); and
/// under [`RimChamfers::Never`] in the last of the room, where nothing is built.
/// [`RimChamfer::Left`], `body` untouched too, where that is not the chamfer asked for: there is
/// no plan; the rim is too sharp somewhere to hold both distances ([`RimRound::held_all_round`]);
/// the boss is too thin for the whole rim's, not for these edges'; the ring's chamfer takes nothing
/// off the part, or takes separate pieces without a reserved arc; the chamfer runs in under
/// material that stands past the rim's end ([`RimRound::turned_over`]); the part comes apart or a
/// hollow in it opens.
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
) -> Result<RimChamfer<Vec<usize>>> {
    let asked = super::rim_chamfers();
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
        let [on_plane, on_wall] = on;
        if !rim.held_all_round(on) || (rim.has_unpicked() && on_plane != on_wall) {
            return Ok(Ok(None));
        }
        let room = rim.room(on);
        // The clipped construction uses the full rim's chamfer as a tool. Its ends are
        // meaningful while that tool can be made, and are not a size limit on a part of the rim.
        if rim.has_unpicked() && (room == Room::Folds || asked == RimChamfers::Asked) {
            return Ok(Ok(None));
        }
        if asked == RimChamfers::Asked {
            super::RIM_SCALES.with(|c| c.set(rim.widest_scales(on)));
            return Ok(Ok(None));
        }
        // In the last of the room it fits, and is refused only where it cannot be made: that names
        // no reason.
        let why = (room == Room::Folds).then_some(RoomReason::OffsetFolds);
        // An equal chamfer's size is the scale of a distance of 1, built before it is named
        // ([`super::blend_impl_tried`]). Of two distances none is named: it would not be built.
        let (kind, size) = match sizes {
            Sizes::Equal(_) => (FitKind::Distance, rim.widest_scales([1.0, 1.0])),
            Sizes::Sides { .. } => (FitKind::Scale, None),
        };
        let folds = match rim.blunt {
            Some(e) if room != Room::Clear && !rim.has_unpicked() => Some(Error::TooLarge {
                size: size.map_or(0.0, |[_, round]| round),
                kind,
                at: edge_point(k, b, e)?,
                face: None,
                why,
                builds: false,
                below: None,
            }),
            _ => None,
        };
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        let turned_over = rim.turned_over(k, b)?;
        let mut points = Vec::new();
        if rim.has_unpicked() {
            for &edge in &picked {
                let Some(point) = edge_point(k, b, edge)? else {
                    return Ok(Ok(None));
                };
                points.push(point);
            }
        }
        Ok(Ok::<_, Error>(Some((
            rim,
            on,
            expect,
            turned_over,
            room,
            folds,
            points,
        ))))
    })??;
    let Some((rim, on, expect, turned_over, room, folds, points)) = planned else {
        return Ok(RimChamfer::Left);
    };
    if room == Room::Folds || asked == RimChamfers::Never {
        return Ok(folds.map_or(RimChamfer::Left, RimChamfer::Refused));
    }
    let taken = match or_refused(taken(&rim, on), folds.as_ref())? {
        RimChamfer::Made(Some(taken)) => taken,
        RimChamfer::Made(None) => return Ok(folds.map_or(RimChamfer::Left, RimChamfer::Refused)),
        RimChamfer::Left => return Ok(RimChamfer::Left),
        RimChamfer::Refused(e) => return Ok(RimChamfer::Refused(e)),
    };
    let cut = less(
        snapshot,
        &rim,
        taken,
        &points,
        (expect, contract, turned_over),
    );
    let (out, made) = match or_refused(cut, folds.as_ref())? {
        RimChamfer::Made(Some(made)) => made,
        RimChamfer::Made(None) | RimChamfer::Left => return Ok(RimChamfer::Left),
        RimChamfer::Refused(e) => return Ok(RimChamfer::Refused(e)),
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(RimChamfer::Made(made))
}

/// `step` of a chamfer round a rim, refused with `folds` where it fails and the chamfer is so near
/// to folding that this is its refusal: left an error, another size would stand in for it. A stop is
/// an error all the same.
fn or_refused<T>(step: Result<T>, folds: Option<&Error>) -> Result<RimChamfer<T>> {
    match (step, folds) {
        (Ok(made), _) => Ok(RimChamfer::Made(made)),
        (Err(e), Some(folds)) if !stops_the_work(&e) => Ok(RimChamfer::Refused(folds.clone())),
        (Err(e), _) => Err(e),
    }
}

/// The unique connected chip that meets the interior points of all picked edges. Another chip
/// may lie under the far side of a slice where the band enters it again.
fn picked_chip(within: Body, points: &[[f64; 3]]) -> Result<Option<Body>> {
    let meets_picks = |chip: &Body| -> Result<bool> {
        for &point in points {
            if chip.classify_point(point)? != PointClass::OnBoundary {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if within.solid_count()? == 1 {
        return Ok(meets_picks(&within)?.then_some(within));
    }
    let (record, _) = within.to_record()?;
    let mut picked = None;
    for region in record.material_regions() {
        let part = record.part(&[region]).map_err(|_| Error::Exception)?;
        let (chip, _) = Body::from_record(&part.brep, false)?;
        if meets_picks(&chip)? && picked.replace(chip).is_some() {
            return Ok(None);
        }
    }
    Ok(picked)
}

/// `part` less `taken`, what the chamfer of the whole of `rim` takes off its ring, and the faces
/// made by index in its native face list. `None` where that is not the chamfer asked for
/// ([`chamfer_round_the_rim`]). `turned_over` is [`RimRound::turned_over`] of `part`.
///
/// # Errors
/// The kernel's errors from the booleans and the reads; the contract's refusals.
fn less(
    part: Body,
    rim: &RimRound,
    taken: Body,
    points: &[[f64; 3]],
    (expect, contract, turned_over): (Expect, Contract, usize),
) -> Result<Option<(Body, Vec<usize>)>> {
    let Some(within) = boolean(part.copy()?, taken.copy()?, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let tool = if rim.has_unpicked() {
        let Some(chip) = picked_chip(within, points)? else {
            return Ok(None);
        };
        chip
    } else {
        if solids_and_shells(&within)?.0 != 1 {
            return Ok(None);
        }
        taken
    };
    if !mark_tool(&tool, rim)? {
        return Ok(None);
    }
    let whole = solids_and_shells(&part)?;
    let Some(out) = boolean(part, tool, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    if solids_and_shells(&out)? != whole {
        return Ok(None);
    }
    let made = with_body("rim_round", &out, |k, b| {
        if rim.turned_over(k, b)? != turned_over || !rim.kept_unpicked(k, b)? {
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

    /// The boss's rim has room for `2 / tan(67.5 deg)` = 0.828 where it is bluntest, at its lowest
    /// point. A chamfer of more is refused there, naming 0.95 of it, but not of a rim whose lowest
    /// part is cut away: what is left of that one has room for more.
    #[test]
    fn a_rim_is_refused_only_for_the_room_at_its_own_bluntest_place() {
        let round_it = |body: &Body, picked: &[usize], d: f64| {
            let sizes = Sizes::Equal(d);
            chamfer_round_the_rim(body, None, picked, sizes, Contract::Closed, None).unwrap()
        };
        let boss = topped(round(slanted(), false));
        let before = volume(&boss);
        let RimChamfer::Refused(Error::TooLarge {
            size, kind, why, ..
        }) = round_it(&boss, &rim(&boss), 0.83)
        else {
            panic!("a chamfer wider than the boss's room is not refused");
        };
        let named = 0.95 * RADIUS * (std::f64::consts::SQRT_2 - 1.0);
        assert!((size - named).abs() < 1e-9, "{size} against {named}");
        assert_eq!(
            (kind, why),
            (FitKind::Distance, Some(RoomReason::OffsetFolds))
        );
        assert_eq!(volume(&boss).to_bits(), before.to_bits());
        let low = make_box([-40.0, -40.0, -40.0], [39.0, 80.0, 80.0]).unwrap();
        let high = cut(round(slanted(), false), low, BooleanOp::Subtract);
        let picked = crate::pick::edges(&high, &[[1.2, 1.6, 1.2]], 1e-3)
            .unwrap()
            .unwrap();
        assert!(matches!(round_it(&high, &picked, 0.83), RimChamfer::Left));
    }

    /// Whatever step of a chamfer nearly folding fails, it is refused as that, so that no other
    /// size stands in for it; a stop, or a chamfer with room, keeps its error.
    #[test]
    fn a_failed_step_of_a_chamfer_nearly_folding_is_its_refusal() {
        let folds = Error::NoRoom;
        let step = |e: Error| -> Result<()> { Err(e) };
        let near = or_refused(step(Error::NotSolid), Some(&folds));
        assert!(matches!(near, Ok(RimChamfer::Refused(Error::NoRoom))));
        assert!(matches!(
            or_refused(step(Error::NotSolid), None),
            Err(Error::NotSolid)
        ));
        for stop in [Error::Cancelled, Error::ChangedMeanwhile] {
            let made = or_refused(step(stop.clone()), Some(&folds));
            assert!(matches!(made, Err(e) if e == stop));
        }
        assert!(matches!(
            or_refused(Ok(()), Some(&folds)),
            Ok(RimChamfer::Made(()))
        ));
    }

    /// `body`'s rim is not chamfered as a whole one.
    fn left(what: &str, body: &Body, sizes: Sizes<'_>) {
        let before = volume(body);
        let picked = rim(body);
        let made = chamfer_round_the_rim(body, None, &picked, sizes, Contract::Closed, None);
        assert!(matches!(made, Ok(RimChamfer::Left)), "{what}");
        assert_eq!(volume(body).to_bits(), before.to_bits(), "{what}");
    }
}
