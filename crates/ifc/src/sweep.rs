//! Adapt decoded profiles to the exact swept regions used by the modelling importer.

use crate::geometry::{CIRCLE_SIDES, Extrusion};
use solidcraft_kernel::services::faceted_exchange::sweep;
pub use sweep::{Frame, Region, Ring, Sweep};

/// A straight extrusion as a prism, within the caller's design limit.
pub fn prism(extrusion: &Extrusion, limit: f64) -> Result<Sweep, String> {
    sweep::prism(&extrusion.as_profile(), limit, CIRCLE_SIDES).map_err(|why| why.to_string())
}

/// Opening sweeps grouped by slab and extended to the host's flush faces.
pub fn slabs(host: &Extrusion, openings: &[Extrusion]) -> Result<Vec<Sweep>, String> {
    sweep::slabs(&host.as_profile(), openings.iter().map(Extrusion::as_profile), CIRCLE_SIDES).map_err(|why| why.to_string())
}
