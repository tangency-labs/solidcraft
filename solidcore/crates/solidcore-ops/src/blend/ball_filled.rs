//! Not upstream: every edge of a convex part of plane faces rounded at the size where the
//! rounds' ball fills the part across, built as what is left: a cube of side `2r` becomes a ball,
//! a square bar `2r` across a capsule.
//!
//! The kernel plans it ([`solidcore::blend::ball_filled::plan`]: the part's offset by the radius
//! is a point or a segment); here the ball is made, or the capsule turned about its segment from
//! a half ball, a line and a half ball, and it replaces the part.

use solidcore::blend::ball_filled::{capsule_meridian, plan, Filled, MeridianPiece};
use solidcore::Vec3;

use super::{blend_expect, done, Blend, BlendOptions};
use crate::session::with_body;
use crate::sweep::Curve;
use crate::{Body, Error, Result};

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The body of `filled`: the ball, or the capsule's meridian (the kernel's) turned a whole turn.
fn build(filled: Filled) -> Result<Body> {
    match filled {
        Filled::Ball { centre, radius } => crate::make_sphere(a3(centre), radius),
        Filled::Capsule { ends, radius } => {
            let turned = capsule_meridian(ends, radius).ok_or(Error::Argument)?;
            let profile = turned.meridian.map(|piece| match piece {
                MeridianPiece::Line { start, end } => Curve::Line {
                    start: a3(start),
                    end: a3(end),
                },
                MeridianPiece::Arc {
                    center,
                    axis,
                    reference,
                    radius,
                    start,
                    end,
                } => Curve::Arc {
                    center: a3(center),
                    axis: a3(axis),
                    reference: a3(reference),
                    radius,
                    start,
                    end,
                },
            });
            crate::sweep::revolve(
                &profile,
                a3(turned.origin),
                a3(turned.axis),
                std::f64::consts::TAU,
                true,
            )
        }
    }
}

/// Every edge of `body` (the asked `edges`, through `order`) rounded at `each` (one radius),
/// refused as taking the faces whole, built as the module says. `body` takes the result; the
/// faces the rounds made, every face of it. `None`, `body` untouched, where the kernel plans
/// nothing (another blend, two radii, an edge not asked, a face not a plane, an edge concave,
/// or the part's offset by the radius not a point or a segment) or the result is not built.
///
/// # Errors
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built; a cancellation.
pub(super) fn ball_filled(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let Some(&r) = each.first() else {
        return Ok(None);
    };
    if kind != Blend::Round || each.iter().any(|&x| x != r) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("ball_filled", &snapshot, |k, b| {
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
        let Some(fill) = plan(k, b, &picked, r)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((fill, expect))))
    })??;
    let Some((fill, expect)) = planned else {
        return Ok(None);
    };
    let out = match build(fill) {
        Ok(out) => out,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    let made = with_body("ball_filled", &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        Ok(Ok::<_, Error>(
            (0..b.face_list().len()).collect::<Vec<usize>>(),
        ))
    })?;
    let Ok(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
