//! Parametric multi-stage radial lift cam planner through `solidcore_ops::cam` and
//! `solidcore::cam`. Computes nothing here: guards the kernel call and maps refusals into
//! [`KernelError`].

pub use solidcore_ops::cam::{
    CamPlan, CamRefusal, CamSpec, CamStage, DEFAULT_SAMPLES_PER_STAGE, LiftLaw, MAX_RADIUS, MAX_SAMPLES_PER_STAGE, MAX_STAGES, MAX_TOTAL_SAMPLES,
    MIN_SAMPLES_PER_STAGE, StageKinematics,
};

use crate::{KernelError, Result, guard};

/// Plan a parametric radial lift cam under the kernel panic guard.
///
/// # Errors
/// [`KernelError::Invalid`] when the cam specification is refused by the kernel (invalid
/// parameters, sweep not summing to 360 degrees, C0 gap, non-positive radius, or roller
/// undercutting); [`KernelError::Internal`] if the kernel panics.
pub fn plan(spec: &CamSpec) -> Result<CamPlan> {
    guard("cam", || solidcore_ops::cam::plan(spec).map_err(|e| KernelError::Invalid(format!("cam: {e}"))))
}
