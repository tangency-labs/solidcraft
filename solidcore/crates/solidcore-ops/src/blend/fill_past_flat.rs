//! Chamfers at a corner whose third edge was chamfered before (tangency-labs/solidcraft#38112),
//! closed as the three made together are: the kernel finds such corners on the body before the
//! chamfers and measures what the concave chamfer's fill lacks past the earlier flat
//! ([`solidcore::blend::fill_past_flat`]), and [`join`] adds it to the chamfered body. This
//! module holds the order of the steps; it computes no geometry of its own.

use solidcore::blend::fill_past_flat::{self as kernel, FillPastFlat};
use solidcore::{EdgeId, Vec3};

use super::{blend_expect, done, tag_step_end_faces, take_step_end_faces, BlendOptions, Blended};
use crate::body::make_tetrahedron;
use crate::boolean::boolean_with;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, PointClass, Result};

/// The fills the equal chamfers of `body`'s edges `edges` (through `order`, or the body's own
/// edge order) lack past earlier flats, `sizes` one distance for all or one an edge. None for
/// arguments the chamfer refuses (the refusal is its own), and none where the plan fails (the
/// chamfers stay as they are made). `body` is unchanged.
///
/// # Errors
/// A stop.
pub(super) fn plan(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Result<Vec<FillPastFlat>> {
    let each: Vec<f64> = match sizes {
        &[one] => vec![one; edges.len()],
        each => each.to_vec(),
    };
    if edges.len() < 2
        || each.len() != edges.len()
        || !each.iter().all(|d| d.is_finite() && *d > 0.0)
    {
        return Ok(Vec::new());
    }
    match plan_on_copy(body, order, edges, &each) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(Vec::new()),
        planned => planned,
    }
}

/// [`plan`] on a copy of `body`, `each` the distance of each edge.
fn plan_on_copy(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
) -> Result<Vec<FillPastFlat>> {
    let (copy, order) = match order {
        Some(o) => {
            let (copy, order) = body.copy_with_order(o)?;
            (copy, Some(order))
        }
        None => (body.copy()?, None),
    };
    let planned = with_body("blend_fill_past_flat", &copy, |k, b| {
        let all = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| all.get(i).copied()).collect();
        match picked {
            Some(picked) => kernel::plan(k, b, &picked, each).map(Some),
            None => Ok(None),
        }
    })?;
    Ok(planned.unwrap_or_default())
}

/// The chamfered `body` with each of `fills` joined on, and `blended` with its faces' indices on
/// the result. `None`, `body` untouched, where a fill does not lie as planned (against the floor
/// and the earlier flat's plane, open air between them) or its join makes or loses a solid.
///
/// # Errors
/// The kernel's from the joins; the contract's refusals of `options`; [`Error::ChangedMeanwhile`]
/// where another call changed `body` meanwhile.
pub(super) fn join(
    body: &Body,
    blended: &Blended,
    fills: &[FillPastFlat],
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let a3 = |v: Vec3| [v.x, v.y, v.z];
    let (mut out, seen) = body.copy_counted()?;
    for fill in fills {
        if out.classify_point(a3(fill.on_floor))? != PointClass::OnBoundary
            || out.classify_point(a3(fill.on_flat))? != PointClass::OnBoundary
            || out.classify_point(a3(fill.inside))? != PointClass::Outside
        {
            return Ok(None);
        }
    }
    let solids = out.solid_count()?;
    let expect = with_body("blend_fill_past_flat", &out, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    tag_step_end_faces(&out, &blended.made)?;
    for fill in fills {
        let piece = make_tetrahedron(fill.corners.map(a3))?;
        let Some(joined) = boolean_with(out, piece, BooleanOp::Union, options.contract)? else {
            return Ok(None);
        };
        out = joined;
    }
    if out.solid_count()? != solids {
        return Ok(None);
    }
    with_body("blend_fill_past_flat", &out, |k, b| {
        done(k, b, expect, options.contract)
    })??;
    let made = take_step_end_faces(&out)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        made,
        ..blended.clone()
    }))
}
