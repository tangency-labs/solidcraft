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

/// The fills a blend's chamfers lack, and the copy of its body that the chamfers and the fills
/// are made on: a stop at any point of either leaves the body as it came in.
pub(super) struct Planned {
    /// The copy.
    pub(super) body: Body,
    /// The caller's order on the copy, where it gave one.
    pub(super) order: Option<crate::Order>,
    /// The fills, at least one.
    pub(super) fills: Vec<FillPastFlat>,
    /// How often the body had been open to change when it was copied.
    seen: u64,
}

impl Planned {
    /// Puts the copy, chamfered, in the place of `body`, the one it was made of.
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`], `body` untouched, where another call changed it meanwhile.
    pub(super) fn install(&self, body: &Body) -> Result<()> {
        if body.take_from_unchanged(&self.body, self.seen) {
            Ok(())
        } else {
            Err(Error::ChangedMeanwhile)
        }
    }
}

/// The fills the equal chamfers of `body`'s edges `edges` (through `order`, or the body's own
/// edge order) lack past earlier flats, `sizes` one distance for all or one an edge. `None` where
/// there is none, for arguments the chamfer refuses (the refusal is its own), and where the plan
/// fails, what it failed with forgotten: the planner asks more of the edges than a chamfer does
/// (that each bounds material, which a sheet's do not), so its failure refuses nothing and the
/// chamfers stay as they are made. `body` is unchanged.
///
/// # Errors
/// A stop; [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn plan(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Result<Option<Planned>> {
    let each: Vec<f64> = match sizes {
        &[one] => vec![one; edges.len()],
        each => each.to_vec(),
    };
    if edges.len() < 2
        || each.len() != edges.len()
        || !each.iter().all(|d| d.is_finite() && *d > 0.0)
    {
        return Ok(None);
    }
    // a fill lies past the end of a straight chamfer
    if super::few_rims::all_close(body, order, edges) {
        return Ok(None);
    }
    let failed = crate::session::failed_so_far();
    match plan_on_copy(body, order, edges, &each) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::failure_back(failed);
            Ok(None)
        }
        planned => planned,
    }
}

/// `body` copied, with `order` on the copy and how often the body had been open to change.
fn copied(body: &Body, order: Option<&crate::Order>) -> Result<(Body, Option<crate::Order>, u64)> {
    Ok(if let Some(o) = order {
        let (copy, order, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(order), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    })
}

/// [`plan`] on a copy of `body`, `each` the distance of each edge. Where it finds a fill, the
/// chamfers get a copy of their own: planning may have built trims on the first.
fn plan_on_copy(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
) -> Result<Option<Planned>> {
    let (copy, copy_order, planned_on) = copied(body, order)?;
    let fills = with_body("blend_fill_past_flat", &copy, |k, b| {
        let all = copy_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| all.get(i).copied()).collect();
        match picked {
            Some(picked) => kernel::plan(k, b, &picked, each).map(Some),
            None => Ok(None),
        }
    })?
    .unwrap_or_default();
    if fills.is_empty() {
        return Ok(None);
    }
    let (copy, copy_order, seen) = copied(body, order)?;
    if seen != planned_on {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Planned {
        body: copy,
        order: copy_order,
        fills,
        seen,
    }))
}

/// The chamfered `body` with each of `fills` joined on, and `blended` with its faces' indices on
/// the result, with those of a fill's own faces that carry a chamfer on and are not one with it
/// after the join. `None`, `body` untouched, where a fill does not lie as planned (against the floor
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
        let on_chamfers = with_body("blend_fill_past_flat", &piece, |_, b| {
            let on = kernel::on_chamfers(b, fill)?;
            let faces = b.face_list().iter().enumerate();
            Ok(Ok::<_, Error>(
                faces
                    .filter(|(_, f)| on.contains(f))
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>(),
            ))
        })??;
        tag_step_end_faces(&piece, &on_chamfers)?;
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
