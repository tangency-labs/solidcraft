//! Not upstream (solidcraft#40576): whether a blend did nothing but cut its body apart, or kept the
//! piece beside it instead of the body.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{brep_volume_default, edge_length};
use crate::query::api_queries::brep_material_census;
use crate::topology::{Brep, EdgeId};

/// The share of a body's volume up to which two volumes are taken as the same.
const SAME_VOLUME: f64 = 1e-9;

/// The share of the chip's own measure, size squared times length, up to which [`only_cut_apart`]
/// takes nothing as taken off: in a large body a thin web's whole chip is under [`SAME_VOLUME`].
const NO_CHIP: f64 = 1e-3;

/// How many of the chip's own measures a chamfer may take off ([`takes_too_much`]). Its section is
/// under half of one setback times the other, so this many are passed only by an angle whose other
/// setback is over eight times the distance.
const MOST_CHIPS: f64 = 4.0;

/// Whether the chamfer `after` is the body `before` cut into more solids, with nothing taken off
/// or filled in: the chamfer's face splits the body and the chip it should have taken stays
/// beside it (solidcraft#40576). A chamfer that cuts a part in two takes its chip off, and is one.
/// `picked` are the chamfered edges of `before`, `sizes` theirs. `false` where the solids can't be
/// counted or a volume or a length can't be measured: the chamfer then stands as it was built.
///
/// # Errors
/// A cancellation.
pub fn only_cut_apart(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<bool> {
    let counted =
        brep_material_census(before).and_then(|was| Ok((was, brep_material_census(after)?)));
    match counted {
        Ok(((was, _), (now, _))) if now > was => {}
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    }
    let Some((was, moved, chip)) = moved_and_chip(k, before, after, picked, sizes)? else {
        return Ok(false);
    };
    Ok(moved <= SAME_VOLUME * was.abs() && moved <= NO_CHIP * chip)
}

/// The share of `before` that the chamfer `after` of `picked` took off, or filled in, where that is far
/// more than a chip along those edges, each its size longer, can hold ([`MOST_CHIPS`]): the piece beside
/// the chamfer was kept instead of the body. `sizes` are the edges' distances, the larger of two. `None`
/// where it is no more than that, and where a volume or a length can't be measured.
///
/// # Errors
/// A cancellation.
pub fn takes_too_much(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Option<f64>> {
    // a chamfer runs on past a short edge's ends by about its size
    let past: f64 = sizes.iter().map(|size| size * size * size).sum();
    let moved = moved_and_chip(k, before, after, picked, sizes)?;
    Ok(moved.and_then(|(was, moved, chip)| {
        let too_much = moved > SAME_VOLUME * was.abs() && moved > MOST_CHIPS * (chip + past);
        too_much.then(|| moved / was.abs())
    }))
}

/// The volume of `before`, by how much that of `after` differs from it, and the chip's own measure:
/// size squared times length over the edges `picked`. `None` where one can't be measured.
fn moved_and_chip(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Option<(f64, f64, f64)>> {
    let mut volumes = [0.0; 2];
    for (volume, body) in volumes.iter_mut().zip([before, after]) {
        let measured = body
            .clone_standing_for_self()
            .and_then(|mut b| brep_volume_default(k, &mut b, 1e-10));
        *volume = match measured {
            Ok(measured) => measured,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
    }
    let mut chip = 0.0;
    for (&edge, size) in picked.iter().zip(sizes) {
        match edge_length(k, before, edge, 1e-6) {
            Ok(length) => chip += size * size * length,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        }
    }
    let [was, now] = volumes;
    Ok(Some((was, (was - now).abs(), chip)))
}
