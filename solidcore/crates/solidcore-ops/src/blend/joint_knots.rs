//! A blend refused beside a swept spline's wall, built once more with the wall written in the
//! pieces between its profile's joints ([`solidcore::topology::brep::joint_knots`],
//! tangency-labs/solidcraft#32052). This module holds the order of the steps; it computes no
//! geometry of its own.

use solidcore::topology::brep::joint_knots::repeat_joint_knots;
use solidcore::EdgeId;

use super::larger_fit;
use crate::session::with_body;
use crate::{Body, Error, Result};

/// What `build` makes of `body` (its picks `edges`, through `order` where one is given), and
/// where that is refused and a wall at an end of a picked edge can be written in pieces, what it
/// makes of the body with such walls so written. The second is made on a copy, installed only
/// when it is built. Refused both times: the first refusal, or of two size refusals the one whose
/// largest fit is larger.
///
/// # Errors
/// Those of `build`; [`Error::ChangedMeanwhile`], `body` untouched, where another call changed it
/// while the copy was built on.
pub(super) fn or_in_pieces<T>(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    build: impl Fn(&Body, Option<&crate::Order>, bool) -> Result<T>,
) -> Result<T> {
    let refused = match build(body, order, false) {
        Err(
            e @ (Error::Argument
            | Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile),
        ) => return Err(e),
        Err(e) => e,
        made => return made,
    };
    let note = crate::session::note();
    let failed = crate::session::failed_so_far();
    let again = match in_pieces(body, order, edges) {
        Ok(Some((copy, copy_order, seen))) => {
            build(&copy, copy_order.as_ref(), true).map(|made| (made, copy, seen))
        }
        Ok(None) => return Err(refused),
        Err(e) => Err(e),
    };
    match again {
        Ok((made, copy, seen)) => {
            if body.take_from_unchanged(&copy, seen) {
                Ok(made)
            } else {
                Err(Error::ChangedMeanwhile)
            }
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(e) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(larger_fit(refused, e))
        }
    }
}

/// A copy of `body` with the walls at the ends of `edges` written in pieces, `order` on the copy,
/// and how often `body` had been open to change when it was copied. `None` where no wall there
/// can be.
fn in_pieces(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Result<Option<(Body, Option<crate::Order>, u64)>> {
    let (copy, copy_order, seen) = super::fill_past_flat::copied(body, order)?;
    let found = with_body("blend_walls_in_pieces", &copy, |k, b| {
        let all = copy_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Vec<EdgeId> = edges.iter().filter_map(|&i| all.get(i).copied()).collect();
        repeat_joint_knots(k, b, &picked)
    })?;
    Ok(found.then_some((copy, copy_order, seen)))
}
