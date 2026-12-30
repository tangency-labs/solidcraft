//! Not upstream (tangency-labs/solidcraft#41856): a convex blend refused because its contact line
//! rolls over a smooth bend of the wall beside its edge just past the edge's end
//! ([`RoomReason::RailLeavesFace`](solidcore::error::RoomReason)), built with the end face its
//! edge ends on raised clear of the bend.
//!
//! The kernel plans it ([`solidcore::blend::end_past_bend`]: which end faces to raise, and how
//! far). Here the steps are built: a copy of the part with each end face offset by its rise, the
//! blend of the same edges on it, and what the copy held past the part cut away again. The end
//! face only cuts the blend off, so the blend within the part is the one of the part itself.

use solidcore::blend::end_past_bend::plan;
use solidcore::blend::past_opening::edges_through;
use solidcore::blend::run_out::RunOutKind;
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::{Brep, EntityRef, FaceId, Vec3};

use super::{
    blend_expect, blend_impl_in, done, edge_point, Asked, Blend, BlendOptions, Corners, InTurn,
    TURN_OVER_ANGLE,
};
use crate::session::with_body;
use crate::{Body, BooleanOp, Contract, Error, Result};

/// The attribute id of the end faces still to raise, and then of the faces the blend on the
/// raised part made, carried through the cut; below [`super::FIRST_PASS_FACE_ID`].
const END_PAST_BEND_ID: u64 = ids::USER_1 - 12;

/// The mark of [`END_PAST_BEND_ID`]: the place of an end face among those planned, or none for a
/// face the blend made.
#[derive(Debug, Clone, PartialEq)]
struct Marked(Option<usize>);

impl AttributeHandlers for Marked {}

fn mark(b: &mut Brep, f: FaceId, which: Option<usize>) -> solidcore::Result<()> {
    b.add_attribute(
        EntityRef::Face(f),
        Attribute::application(END_PAST_BEND_ID, Behavior::Copy, Marked(which)),
    )?;
    Ok(())
}

/// The parts of the way through the rise's room to raise the end faces to, in the order tried. The
/// blend is the same at each that builds; the executives, which find where its contact line crosses
/// the bend, do not build it at each. First a low one, which keeps the blend from running on past a
/// short bend's far end; the rest are where, beside a curved edge the blend goes on round, it
/// built at the sizes the low one did not.
const RISES: [f64; 4] = [0.2, 0.6, 0.8, 0.1];

/// The refusal of a try whose raised part does not hold the whole part and its picked edges.
const NOT_FOUND: &str = "a blend past a bend where raising its end face takes from the part";

/// Whether `f` carries a mark of [`END_PAST_BEND_ID`], taken off it.
fn take_mark(b: &mut Brep, f: FaceId) -> solidcore::Result<bool> {
    let held: Vec<AttributeHandle> = b
        .entity_attributes(EntityRef::Face(f))
        .iter()
        .filter(|(_, a)| a.attribute_id() == END_PAST_BEND_ID)
        .map(|&(h, _)| h)
        .collect();
    for &h in &held {
        b.remove_attribute(EntityRef::Face(f), h)?;
    }
    Ok(!held.is_empty())
}

/// The convex blend `kind` of `asked` on `body`, refused because a contact line leaves its face,
/// built as the module says. `body` takes the result; the faces the blend made, by index in its
/// face list. `None`, `body` untouched, where the kernel plans no end face to raise.
///
/// # Errors
/// The last try's, where an end face cannot be raised, the picked edges are not found again on the
/// raised part, it lacks some of the part or the blend there is refused at each of [`RISES`]; at
/// once the steps' cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn blend_past_bend(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let mut tried = Ok(None);
    for part in RISES {
        tried = blend_past_bend_raised(body, asked, kind, options, part);
        if !matches!(&tried, Err(e) if !super::ends_the_work(e)) {
            break;
        }
    }
    tried
}

/// [`blend_past_bend`]'s one try, the end faces raised `part` of the way through their room.
fn blend_past_bend_raised(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
    part: f64,
) -> Result<Option<Vec<usize>>> {
    let section = match kind {
        Blend::Round => RunOutKind::Round,
        Blend::Chamfer => RunOutKind::Chamfer,
        _ => return Ok(None),
    };
    let (raised, order, seen) = if let Some(o) = asked.order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("blend_past_bend", &raised, |k, b| {
        let edge_order = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(asked.edges.len());
        for &i in asked.edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let plans = plan(k, b, &picked, section, asked.each, TURN_OVER_ANGLE)?;
        if plans.is_empty() {
            return Ok(Ok(None));
        }
        // Where the contact line also leaves the wall at the edge's other end, over a rim beside
        // the end face there, the blend builds, where it does, only once the refused blend is run
        // again with the seams its contact crosses split. Before that no raised part helps, and
        // making them takes far longer than the refusal (#42155).
        if super::seam_split() != super::SeamSplit::Armed
            && plans.iter().any(|p| p.leaves_at_the_other_end)
        {
            return Ok(Ok(None));
        }
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some([x, y, z]) => mids.push(Vec3::new(x, y, z)),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        for (i, p) in plans.iter().enumerate() {
            mark(b, p.end_face, Some(i))?;
        }
        let rises: Vec<f64> = plans.iter().map(|p| p.rise(part)).collect();
        Ok(Ok::<_, Error>(Some((rises, mids, expect))))
    })??;
    let Some((rises, mids, expect)) = planned else {
        return Ok(None);
    };
    for (which, &rise) in rises.iter().enumerate() {
        let at = with_body("blend_past_bend", &raised, |_, b| {
            let marked = Marked(Some(which));
            Ok(Ok::<_, Error>(b.face_list().iter().position(|&f| {
                b.entity_attributes(EntityRef::Face(f))
                    .iter()
                    .any(|(_, a)| a.application_value::<Marked>() == Some(&marked))
            })))
        })??;
        let Some(at) = at else {
            return Err(Error::Unsupported(NOT_FOUND));
        };
        crate::offset::offset_faces_with(
            &raised,
            &raised.own_order(),
            &[at],
            rise,
            Contract::Closed,
        )?;
    }
    let edges = with_body("blend_past_bend", &raised, |k, b| {
        for f in b.face_list().to_vec() {
            take_mark(b, f)?;
        }
        let tolerance = solidcore::geom::tol::brep_approx_tol_3d(
            k,
            b,
            solidcore::geom::tol::SmallTopoType::default(),
        );
        let mut at = Vec::with_capacity(mids.len());
        for &m in &mids {
            let [e] = edges_through(k, b, m, tolerance)?[..] else {
                return Ok(Err(Error::Unsupported(NOT_FOUND)));
            };
            match b.edge_list().iter().position(|&n| n == e) {
                Some(i) if !at.contains(&i) => at.push(i),
                _ => return Ok(Err(Error::Unsupported(NOT_FOUND))),
            }
        }
        Ok(Ok(at))
    })??;
    // the raised part as it is before the blend, for the checks after it
    let before = raised.copy()?;
    // the caller's judge is asked of the body it keeps ([`done`] below), not of the raised part
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let blended = blend_impl_in(
        &raised,
        None,
        kind,
        &edges,
        asked.each,
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        asked.split,
    )?
    .made;
    with_body("blend_past_bend", &raised, |_, b| {
        let faces = b.face_list().to_vec();
        for &f in blended.iter().filter_map(|&i| faces.get(i)) {
            mark(b, f, None)?;
        }
        Ok(Ok::<_, Error>(()))
    })??;
    // Asked once the blend builds, as most raised parts that cannot be blended are refused above in
    // a fraction of the time these cuts take (#42155).
    // The faces beside a raised one are extended with it, and can run into something that stands on
    // it (the slope beside a boss on the part's top): the raised part then lacks some of the part,
    // and the blend on it would too.
    if crate::boolean::boolean(body.copy()?, before.copy()?, BooleanOp::Subtract)?.is_some() {
        return Err(Error::Unsupported(NOT_FOUND));
    }
    // what the raised part holds past the part, cut away again at the end
    let Some(past) = crate::boolean::boolean(before, body.copy()?, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(NOT_FOUND));
    };
    let Some(out) = crate::boolean::boolean(raised, past, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(NOT_FOUND));
    };
    let made = with_body("blend_past_bend", &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            if take_mark(b, f)? {
                made.push(i);
            }
        }
        Ok(Ok(made))
    })??;
    if made.is_empty() {
        return Err(Error::Unsupported(NOT_FOUND));
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    use super::super::{with_seam_split, SeamSplit, SplitEnds};
    use super::*;

    /// A block 22 high whose top slopes down to `start` over the end `y = 0`, and whose wall
    /// `x = 0` turns 2.2 past the slope's end onto a round of radius 6; and the slope's edge on
    /// that wall.
    #[allow(clippy::disallowed_methods)] // the test's own part, not ops geometry
    fn sloped(start: f64) -> (Body, usize) {
        let extrude = |plane: &Plane, outer: Loop2, from: f64, to: f64| {
            let holes = Vec::new();
            crate::prism::extrude_planar_regions(plane, &[Region2 { outer, holes }], from, to)
                .unwrap()
        };
        let polygon = |points: &[[f64; 2]]| {
            let points: Vec<_> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
            Loop2::polygon(&points)
        };
        let end = (22.0 - start) / 0.6;
        let (bend, back) = (end + 2.2, end + 20.0);
        let mut plan = polygon(&[
            [0.0, bend],
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, back],
            [6.0, back],
            [6.0, bend + 6.0],
        ]);
        plan.segs.pop();
        plan.segs.push(Seg2::Arc {
            center: Vec2::new(6.0, bend),
            radius: 6.0,
            start: std::f64::consts::FRAC_PI_2,
            sweep: std::f64::consts::FRAC_PI_2,
        });
        let block = extrude(&Plane::XY, plan, 0.0, 22.0);
        let over = polygon(&[[-1.0, start - 0.6], [end + 5.0, 25.0], [-1.0, 25.0]]);
        let over = extrude(&Plane::YZ, over, -1.0, 21.0);
        let part = crate::boolean::boolean(block, over, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (_, order) = part.to_record().unwrap();
        let middle = [0.0, end / 2.0, (start + 22.0) / 2.0];
        let edge = (0..order.edges.len())
            .find(|&i| {
                let at = part.edge_middle(&order, i).unwrap();
                (0..3).all(|k| (at[k] - middle[k]).abs() < 1e-6)
            })
            .unwrap();
        (part, edge)
    }

    /// A round of radius 2 on the slope's edge, whose contact line crosses the wall's bend past
    /// the edge's end. Where the slope starts 1.7 over the bottom, the line also leaves the wall
    /// over the bottom at that end, and the end face is raised only once the refused round runs
    /// again with its seams split (#42155); where it starts 6 over it, at once.
    #[test]
    fn a_round_that_starts_low_raises_its_end_face_only_with_the_seams_split() {
        crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
            .unwrap();
        for (start, state, raised) in [
            (6.0, SeamSplit::Watching(false), true),
            (1.7, SeamSplit::Watching(false), false),
            (1.7, SeamSplit::Armed, true),
        ] {
            let (part, edge) = sloped(start);
            let (_, order) = part.to_record().unwrap();
            let asked = Asked {
                order: Some(&order),
                edges: &[edge],
                each: &[2.0],
                edge_turns: &[],
                split: SplitEnds::No,
            };
            let run = || blend_past_bend(&part, asked, Blend::Round, BlendOptions::default());
            let made = with_seam_split(state, run).0;
            assert_eq!(
                made.as_ref().is_ok_and(Option::is_none),
                !raised,
                "{start} {state:?}: {made:?}"
            );
        }
    }
}
