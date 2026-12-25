//! How far the centre of a process may move, as a tool wears or a machine is set up again.

use cad_geom::process_drift;

use super::ProcessRefusal;

/// How far a normal process's mean may be from where it is stated, to each side. Nobody knows how often
/// it is where, so drifts add up in full, as in a worst case.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Drift {
    #[default]
    None,
    /// At most this many mm. The spread around the mean stays as stated.
    Limit(f64),
    /// This share, 0 to 1, of half the width of the drawing's limits. Only the rest of that width is
    /// left to the spread, so it needs a spread that is taken from the limits.
    Share(f64),
}

impl Drift {
    /// The drift in mm and the half width left to the spread, of `half_width`.
    pub(super) fn split(self, half_width: f64) -> Result<process_drift::Drift, ProcessRefusal> {
        match self {
            Self::None => Ok(process_drift::Drift { mean: 0.0, spread: half_width }),
            Self::Limit(drift) if drift.is_finite() && drift >= 0.0 => Ok(process_drift::Drift { mean: drift, spread: half_width }),
            Self::Limit(_) => Err(ProcessRefusal::Drift),
            Self::Share(share) if (0.0..=1.0).contains(&share) => process_drift::split(half_width, share).ok_or(ProcessRefusal::Overflow),
            Self::Share(_) => Err(ProcessRefusal::ShiftShare),
        }
    }
}

#[cfg(test)]
#[path = "drift_tests.rs"]
mod tests;
