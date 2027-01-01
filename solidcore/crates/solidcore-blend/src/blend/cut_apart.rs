//! Not upstream (solidcraft#40576): whether a blend did nothing but cut its body apart.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{brep_volume_default, edge_length};
use crate::query::api_queries::brep_material_census;
use crate::topology::{Brep, EdgeId};

/// The share of a body's volume up to which [`only_cut_apart`] takes two volumes as the same.
const SAME_VOLUME: f64 = 1e-9;

/// The share of the chip's own measure, size squared times length, up to which [`only_cut_apart`]
/// takes nothing as taken off: in a large body a thin web's whole chip is under [`SAME_VOLUME`].
const NO_CHIP: f64 = 1e-3;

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
    let mut volumes = [0.0; 2];
    for (volume, body) in volumes.iter_mut().zip([before, after]) {
        let measured = body
            .clone_standing_for_self()
            .and_then(|mut b| brep_volume_default(k, &mut b, 1e-10));
        *volume = match measured {
            Ok(measured) => measured,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
    }
    let mut chip = 0.0;
    for (&edge, size) in picked.iter().zip(sizes) {
        match edge_length(k, before, edge, 1e-6) {
            Ok(length) => chip += size * size * length,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
    }
    let [was, now] = volumes;
    let moved = (was - now).abs();
    Ok(moved <= SAME_VOLUME * was.abs() && moved <= NO_CHIP * chip)
}
