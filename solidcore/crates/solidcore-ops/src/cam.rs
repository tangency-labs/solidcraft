//! Parametric multi-stage radial lift cam planner: delegates all kinematics, roller-follower
//! offset geometry, and undercutting checks to [`solidcore::cam`]. This module performs no
//! floating-point arithmetic.

pub use solidcore::cam::{
    CamPlan, CamRefusal, CamSpec, CamStage, LiftLaw, StageKinematics, DEFAULT_SAMPLES_PER_STAGE,
    MAX_RADIUS, MAX_SAMPLES_PER_STAGE, MAX_STAGES, MAX_TOTAL_SAMPLES, MIN_SAMPLES_PER_STAGE,
};

/// Plan a multi-stage radial lift cam through the kernel's [`solidcore::cam::plan`].
///
/// # Errors
/// Returns [`CamRefusal`] when the specification is invalid, open, non-positive in radius, or
/// undercuts the follower roller.
pub fn plan(spec: &CamSpec) -> Result<CamPlan, CamRefusal> {
    solidcore::cam::plan(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_cam_plan_delegates_to_kernel() {
        let spec = CamSpec {
            base_radius: 25.0,
            roller_radius: 4.0,
            stages: vec![CamStage {
                law: LiftLaw::Dwell,
                sweep_deg: 360.0,
                start_lift: 0.0,
                end_lift: 0.0,
            }],
            samples_per_stage: DEFAULT_SAMPLES_PER_STAGE,
        };
        let planned = plan(&spec).expect("valid dwell cam");
        assert!(planned.c0_continuous);
        assert!(planned.c1_continuous);
        assert_eq!(planned.stages.len(), 1);
    }
}
