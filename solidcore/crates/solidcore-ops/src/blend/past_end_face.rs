//! Not upstream (tangency-labs/solidcraft#38845): a convex round refused because its end passes
//! over the wall it should end on ([`crate::RoomReason::EndPassesOverEndFace`]), built as the part
//! is drawn with the wall's boss joined last: the round on the part without the boss, cut from
//! the part up to the boss.
//!
//! The kernel plans it ([`solidcore::blend::past_end_face`]: the flat face the wall stands on, and
//! the wall's surface carried on); here the steps are built with the booleans. Of what the round
//! takes off the part cut level with the flat face, only the pieces at the picked edges are cut
//! from the part, so nothing on the wall's far side changes.

use solidcore::blend::past_end_face::{makes_up, plan};
use solidcore::blend::past_opening::join_run_on;

use super::past_opening::{edges_again, within, without};
use super::{
    blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn, SplitEnds,
};
use crate::measure::PointClass;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The accuracy the volumes are measured at, relative.
const MEASURED: f64 = 1e-9;

/// The solids of `band` that one of `mids` lies on or in, each as a body.
///
/// # Errors
/// The kernel's errors from the record and the classification.
fn pieces_at(band: &Body, mids: &[[f64; 3]]) -> Result<Vec<Body>> {
    let (record, _) = band.to_record()?;
    let mut pieces = Vec::new();
    for region in record.material_regions() {
        let part = record.part(&[region]).map_err(|_| Error::Exception)?;
        let (piece, _) = Body::from_record(&part.brep, true)?;
        for mid in mids {
            if piece.classify_point(*mid)? != PointClass::Outside {
                pieces.push(piece);
                break;
            }
        }
    }
    Ok(pieces)
}

/// The convex round of `each` (one radius) on the edges at `edges` of `body` (through `order`),
/// refused as passing over the wall it ends on, built as the module says. `body` takes the result;
/// the faces the round made, by index in its face list. `None`, `body` untouched, where the kernel
/// plans no such end, the edges are not found again on the levelled part, the round there is
/// refused, the round goes on behind the wall, or a cut gives nothing or loses material.
///
/// # Errors
/// The round's cancellation, the session running out of fuel, a boolean's failure, and
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn round_past_end_face(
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
    let planned = with_body("round_past_end_face", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::new();
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let Some(plan) = plan(k, b, &picked)? else {
            return Ok(Ok(None));
        };
        let mut mids = Vec::new();
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((plan, mids, expect))))
    })??;
    let Some((plan, mids, expect)) = planned else {
        return Ok(None);
    };
    // the part cut level with the flat face, the rim's curves cut at the boss's foot joined again
    let Some(rounded) = within(&snapshot, plan.level)? else {
        return Ok(None);
    };
    with_body("round_past_end_face", &rounded, |k, b| {
        let at = b.vertex_list().to_vec();
        join_run_on(k, b, &at)?;
        Ok(Ok::<_, Error>(()))
    })??;
    let level = rounded.copy()?;
    let Some((at, _)) = edges_again(&rounded, &mids, plan.tolerance)? else {
        return Ok(None);
    };
    // the caller's judge is asked of the body it keeps ([`done`] below), not of this one
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    match blend_impl_in(
        &rounded,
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
        Ok(_) => {}
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    }
    // what the round took off, up to the walls
    let Some(mut band) = crate::boolean::boolean(level, rounded.copy()?, BooleanOp::Subtract)?
    else {
        return Ok(None);
    };
    for end in &plan.ends {
        let Some(rest) = without(&band, end.material)? else {
            return Ok(None);
        };
        band = rest;
    }
    let pieces = pieces_at(&band, &mids)?;
    let mut taken = Vec::new();
    let mut out = snapshot.copy()?;
    for piece in pieces {
        for end in &plan.ends {
            let foot = [end.foot.x, end.foot.y, end.foot.z];
            if piece.classify_point(foot)? != PointClass::Outside {
                return Ok(None);
            }
        }
        taken.push(piece.volume(MEASURED)?);
        let Some(cut) = crate::boolean::boolean(out, piece, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = cut;
    }
    if taken.is_empty()
        || out.solid_count()? != snapshot.solid_count()?
        || !makes_up(snapshot.volume(MEASURED)?, &taken, out.volume(MEASURED)?)
    {
        return Ok(None);
    }
    with_body("round_past_end_face", &out, |k, b| {
        done(k, b, expect, options.contract)
    })??;
    // the round's faces: those within the part as it was that lie on the levelled part's round
    // (a wall carried on down is within it too, and on no face of the round)
    let order = out.own_order();
    let mut made = Vec::new();
    for i in 0..order.faces.len() {
        let p = out.face_internal_point(&order, i)?;
        if snapshot.classify_point(p)? == PointClass::Inside
            && rounded.classify_point(p)? == PointClass::OnBoundary
        {
            made.push(i);
        }
    }
    if made.is_empty() {
        return Ok(None);
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::boolean;
    use solidcore::math::det;
    use solidcore::Vec3;

    /// The body's edge whose midpoint is nearest `p`.
    #[allow(clippy::disallowed_methods)] // the test's own point matching, not ops geometry
    fn edge_near(body: &Body, p: Vec3) -> usize {
        with_body("edge_near", body, |k, b| {
            let mut best = (f64::INFINITY, 0);
            for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                if let Some(q) = edge_point(k, b, e)? {
                    let d = p.distance(Vec3::new(q[0], q[1], q[2]));
                    if d < best.0 {
                        best = (d, i);
                    }
                }
            }
            Ok(Ok::<_, Error>(best.1))
        })
        .unwrap()
        .unwrap()
    }

    /// A 40 x 20 x 10 block whose rim at y = 0 is a straight line, and a bar of radius 4 lying on
    /// it across the rim, its axis along y at x = 20, z = 9, its end flush with y = 0. Its feet
    /// are at 20 +- sqrt(15), and its flanks widen below the top. A round of 1 along the rim's
    /// right half ends on the bar's cylinder carried on: at the depth t under the top the
    /// cylinder is sqrt(16 - (1 - t)^2) wide, and the round takes w = 1 - sqrt(1 - (1 - t)^2)
    /// there, so it takes (1 - pi/4)(20 - sqrt(15)) less the integral over t of
    /// w (sqrt(16 - (1 - t)^2) - sqrt(15)). Built by this route it is the body the kernel's own
    /// end makes, with one face told as the round's.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn a_round_cut_off_at_a_bar_is_the_one_that_ends_on_it() {
        crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
            .unwrap();
        let part = || {
            let block = crate::make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
            let circle = crate::sweep::revolve(
                &[
                    line([20.0, 0.0, 9.0], [24.0, 0.0, 9.0]),
                    line([24.0, 0.0, 9.0], [24.0, 15.0, 9.0]),
                    line([24.0, 15.0, 9.0], [20.0, 15.0, 9.0]),
                    line([20.0, 15.0, 9.0], [20.0, 0.0, 9.0]),
                ],
                [20.0, 0.0, 9.0],
                [0.0, 1.0, 0.0],
                std::f64::consts::TAU,
                true,
            )
            .unwrap();
            boolean(block, circle, BooleanOp::Union).unwrap().unwrap()
        };
        let foot = 20.0 + 15.0_f64.sqrt();
        let rim = Vec3::new(0.5 * (foot + 40.0), 0.0, 10.0);
        let steps = 20_000;
        let bulge: f64 = (0..steps)
            .map(|i| {
                // t = (1 - cos a) / 2, which evens out the root at each end
                let a = (f64::from(i) + 0.5) * std::f64::consts::PI / f64::from(steps);
                let (s, c) = det::sin_cos(a);
                let up = 1.0 - 0.5 * (1.0 - c);
                let w = 1.0 - (1.0 - up * up).max(0.0).sqrt();
                let wide = (16.0 - up * up).sqrt() - 15.0_f64.sqrt();
                w * wide * 0.5 * s * std::f64::consts::PI / f64::from(steps)
            })
            .sum();
        let takes = (1.0 - std::f64::consts::FRAC_PI_4) * (40.0 - foot) - bulge;
        let own = part();
        let before = own.volume(1e-10).unwrap();
        crate::blend::blend(
            &own,
            Blend::Round,
            &[edge_near(&own, rim)],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let routed = part();
        let made = round_past_end_face(
            &routed,
            None,
            &[edge_near(&routed, rim)],
            &[1.0],
            BlendOptions::default(),
            SplitEnds::No,
        )
        .unwrap()
        .expect("the bar's flank is such a wall");
        assert_eq!(made.len(), 1);
        for (what, body) in [("the kernel's end", &own), ("this route", &routed)] {
            let took = before - body.volume(1e-10).unwrap();
            assert!((took - takes).abs() < 1e-5, "{what}: {took}, for {takes}");
        }
    }

    fn line(start: [f64; 3], end: [f64; 3]) -> crate::sweep::Curve {
        crate::sweep::Curve::Line { start, end }
    }
}
