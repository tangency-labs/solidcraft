//! Parametric multi-stage radial lift cam kinematics and exact roller-follower profile
//! generation (not upstream).
//!
//! Computes exact radial cam pitch curves, roller-follower offset cam surfaces, effective lever
//! radii (`|dR/dtheta|`), pressure angles, pitch-curve radii of curvature, boundary continuity
//! checks, and undercutting detection from ordered angular lift stages.
//!
//! # References
//! - R. L. Norton, *Cam Design and Manufacturing Handbook*, 2nd ed., Industrial Press, 2009,
//!   ch. 2 (basic cam motion laws: dwell, constant velocity / Archimedean spiral, simple harmonic
//!   motion, cycloidal displacement) and ch. 6 (pitch curve, translating roller-follower offset
//!   profile, pressure angle, radius of curvature eq. 6.9, undercutting criterion).
//! - J. E. Shigley and J. J. Uicker, *Theory of Machines and Mechanisms*, 2nd ed., McGraw-Hill,
//!   1995, ch. 6 (cam design and follower kinematics).
//!
//! Hostile input is refused with [`CamRefusal`], never a panic.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use cad_geom::det::DetMath;
use cad_geom::rolling_circle::rolling_circle_cut;
use std::f64::consts::{PI, TAU};

/// Maximum number of angular stages accepted in one cam specification.
pub const MAX_STAGES: usize = 64;

/// Maximum base or roller radius accepted (mm).
pub const MAX_RADIUS: f64 = 10_000.0;

/// Minimum profile samples per stage.
pub const MIN_SAMPLES_PER_STAGE: usize = 8;

/// Default profile samples per stage.
pub const DEFAULT_SAMPLES_PER_STAGE: usize = 36;

/// Maximum profile samples per stage.
pub const MAX_SAMPLES_PER_STAGE: usize = 360;

/// Maximum total sampled points across all stages.
pub const MAX_TOTAL_SAMPLES: usize = 4_096;

/// Tolerance on total stage sweep sum around 360 degrees (degrees).
pub const SWEEP_TOL_DEG: f64 = 1e-4;

/// Tolerance on C0 lift continuity between stages and across 360 degrees (mm).
pub const LIFT_TOL_MM: f64 = 1e-6;

/// Tolerance on C1 slope continuity `dR/dtheta` between stages (mm/rad).
pub const SLOPE_TOL_MM_PER_RAD: f64 = 1e-6;

/// Minimum permitted cam surface radius `base_radius + lift` (mm).
const MIN_CAM_RADIUS: f64 = 1e-3;

/// Minimum safety margin above roller radius for convex pitch-curve curvature (mm).
const UNDERCUT_MARGIN_MM: f64 = 1e-4;

/// Number of arc points used to bridge a concave C1 corner for a roller follower.
const CONCAVE_FILLET_STEPS: usize = 8;

/// Radial follower lift law over one angular stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiftLaw {
    /// Constant lift (`s(u) = s0`, zero velocity and acceleration).
    Dwell,
    /// Constant radial velocity (Archimedean spiral, `s(u) = s0 + h*u`).
    Linear,
    /// Simple harmonic motion (`s(u) = s0 + (h/2)*(1 - cos(pi*u))`).
    Harmonic,
    /// Cycloidal displacement (`s(u) = s0 + h*(u - sin(2*pi*u)/(2*pi))`).
    Cycloidal,
}

/// One angular stage of a multi-stage radial lift cam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CamStage {
    /// Motion law across this stage.
    pub law: LiftLaw,
    /// Angular sweep of this stage in degrees (must be positive).
    pub sweep_deg: f64,
    /// Radial lift above the base circle at the start of this stage (mm).
    pub start_lift: f64,
    /// Radial lift above the base circle at the end of this stage (mm).
    pub end_lift: f64,
}

/// Input specification for a parametric radial lift cam.
#[derive(Clone, Debug, PartialEq)]
pub struct CamSpec {
    /// Base circle radius `R0` of the cam surface at zero lift (mm, `> 0`).
    pub base_radius: f64,
    /// Translating follower roller radius `r_f` (mm, `>= 0`; `0` for knife-edge follower).
    pub roller_radius: f64,
    /// Ordered angular stages whose sweeps sum to 360 degrees.
    pub stages: Vec<CamStage>,
    /// Number of exact profile samples generated per stage (`8..=360`).
    pub samples_per_stage: usize,
}

/// Why a cam specification was refused.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CamRefusal {
    /// `base_radius` is not finite, not positive, or exceeds [`MAX_RADIUS`].
    #[error("base_radius must be finite and between 0 and {MAX_RADIUS} mm (got {0})")]
    InvalidBaseRadius(f64),
    /// `roller_radius` is not finite, negative, or exceeds [`MAX_RADIUS`].
    #[error("roller_radius must be finite and between 0 and {MAX_RADIUS} mm (got {0})")]
    InvalidRollerRadius(f64),
    /// No stages were provided.
    #[error("cam specification must include at least one stage")]
    EmptyStages,
    /// More than [`MAX_STAGES`] stages were provided.
    #[error("cam specification has {0} stages; maximum is {MAX_STAGES}")]
    TooManyStages(usize),
    /// `samples_per_stage` is outside `MIN_SAMPLES_PER_STAGE..=MAX_SAMPLES_PER_STAGE`.
    #[error("samples_per_stage must be between {MIN_SAMPLES_PER_STAGE} and {MAX_SAMPLES_PER_STAGE} (got {0})")]
    InvalidSamplesPerStage(usize),
    /// Total sampled points exceed [`MAX_TOTAL_SAMPLES`].
    #[error("total cam profile samples ({0}) exceed maximum ({MAX_TOTAL_SAMPLES})")]
    TooManySamples(usize),
    /// A stage has a non-finite or non-positive sweep angle.
    #[error("stage {stage}: sweep_deg must be finite and positive (got {sweep_deg})")]
    InvalidStageSweep {
        /// Zero-based stage index.
        stage: usize,
        /// Rejected sweep angle in degrees.
        sweep_deg: f64,
    },
    /// A stage's sweep is so small against its lift that the lift's rate over the angle, its
    /// acceleration, or the pitch curve's radius of curvature they give is not a finite number.
    #[error("stage {stage}: sweep_deg ({sweep_deg:e}) is too small for the lift across it: the lift's rate over the angle is not a finite number")]
    SweepTooSmall {
        /// Zero-based stage index.
        stage: usize,
        /// The sweep angle in degrees.
        sweep_deg: f64,
    },
    /// A stage has non-finite or out-of-range lifts.
    #[error("stage {stage}: start_lift ({start_lift}) and end_lift ({end_lift}) must be finite and within ±{MAX_RADIUS} mm")]
    InvalidStageLift {
        /// Zero-based stage index.
        stage: usize,
        /// Rejected start lift (mm).
        start_lift: f64,
        /// Rejected end lift (mm).
        end_lift: f64,
    },
    /// A dwell stage changed lift between start and end.
    #[error("stage {stage}: dwell stage must keep constant lift (start {start_lift} mm ≠ end {end_lift} mm)")]
    DwellLiftChanged {
        /// Zero-based stage index.
        stage: usize,
        /// Start lift (mm).
        start_lift: f64,
        /// End lift (mm).
        end_lift: f64,
    },
    /// The stage sweeps did not sum to 360 degrees.
    #[error("stage sweeps must sum to 360° (got {total_sweep_deg:.6}°)")]
    TotalSweepNotFullCircle {
        /// Sum of all stage sweeps in degrees.
        total_sweep_deg: f64,
    },
    /// Two consecutive stages do not meet at the same lift (C0 discontinuity).
    #[error("stage {stage}: start_lift ({next_start_lift} mm) does not match previous stage end_lift ({prev_end_lift} mm)")]
    StageGap {
        /// Zero-based stage index whose start lift mismatched.
        stage: usize,
        /// Previous stage end lift (mm).
        prev_end_lift: f64,
        /// This stage start lift (mm).
        next_start_lift: f64,
    },
    /// The last stage end lift does not close back to the first stage start lift.
    #[error("cam profile is not closed: last stage end_lift ({last_end_lift} mm) ≠ first stage start_lift ({first_start_lift} mm)")]
    ClosureGap {
        /// First stage start lift (mm).
        first_start_lift: f64,
        /// Last stage end lift (mm).
        last_end_lift: f64,
    },
    /// Cam surface radius `base_radius + lift` fell to or below zero.
    #[error("stage {stage} at {angle_deg:.2}°: cam surface radius ({cam_radius:.4} mm) must stay positive")]
    NonPositiveRadius {
        /// Zero-based stage index.
        stage: usize,
        /// Angle in degrees.
        angle_deg: f64,
        /// Evaluated cam surface radius (mm).
        cam_radius: f64,
    },
    /// Roller follower undercuts the cam surface (convex pitch curvature radius `<= roller_radius`).
    #[error(
        "stage {stage} at {angle_deg:.2}°: roller radius ({roller_radius:.4} mm) undercuts cam \
         (minimum convex pitch-curve radius of curvature is {min_curvature_radius:.4} mm)"
    )]
    Undercut {
        /// Zero-based stage index.
        stage: usize,
        /// Angle in degrees where undercutting occurs.
        angle_deg: f64,
        /// Minimum convex pitch-curve radius of curvature at the violation (mm).
        min_curvature_radius: f64,
        /// Follower roller radius (mm).
        roller_radius: f64,
    },
    /// The roller, riding one part of the profile, cuts into another part of it: a lobe narrower
    /// than the roller, which the point-by-point curvature check cannot see.
    #[error(
        "stage {stage} at {angle_deg:.2}°: the roller cuts into the part of the cam's profile it touches at \
         {profile_angle_deg:.2}°, which lies {clearance:.4} mm from the roller's centre, inside its {roller_radius:.4} mm \
         radius: the lobe is too narrow for this roller; use a smaller roller or spread the lift over a wider sweep"
    )]
    RollerCutsProfile {
        /// Zero-based stage index of the roller's position.
        stage: usize,
        /// Angle in degrees of the roller's position.
        angle_deg: f64,
        /// The cam angle at which the roller touches the profile point it cuts into (the point
        /// itself lies off that angle's radius, where the roller's normal puts it).
        profile_angle_deg: f64,
        /// Distance from the roller's centre to that profile point (mm), less than its radius.
        clearance: f64,
        /// Follower roller radius (mm).
        roller_radius: f64,
    },
}

/// Analytical kinematic report for one stage of a planned cam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageKinematics {
    /// Motion law of this stage.
    pub law: LiftLaw,
    /// Stage start angle in degrees.
    pub start_angle_deg: f64,
    /// Stage end angle in degrees.
    pub end_angle_deg: f64,
    /// Lift at the start of this stage (mm).
    pub start_lift: f64,
    /// Lift at the end of this stage (mm).
    pub end_lift: f64,
    /// Peak effective lever radius `max |dR/dtheta|` in this stage (mm/rad).
    pub max_lever_radius: f64,
    /// Peak pressure angle `max |atan(R'/R_p)|` in this stage (degrees).
    pub max_pressure_angle_deg: f64,
    /// Minimum convex pitch-curve radius of curvature in this stage (mm), or `None` if never convex.
    pub min_curvature_radius: Option<f64>,
    /// Whether `dR/dtheta` is C1-continuous across the entry boundary of this stage.
    pub c1_entry: bool,
}

/// Complete exact cam plan: kinematic diagnostics, pitch curve, and offset cam surface curves.
#[derive(Clone, Debug, PartialEq)]
pub struct CamPlan {
    /// Base circle radius `R0` (mm).
    pub base_radius: f64,
    /// Follower roller radius `r_f` (mm).
    pub roller_radius: f64,
    /// Maximum lift across all stages (mm).
    pub max_lift: f64,
    /// Minimum lift across all stages (mm).
    pub min_lift: f64,
    /// Overall peak effective lever radius `max |dR/dtheta|` (mm/rad).
    pub max_lever_radius: f64,
    /// Overall peak pressure angle (degrees).
    pub max_pressure_angle_deg: f64,
    /// Minimum convex pitch-curve radius of curvature over the full 360-degree cycle (mm).
    pub min_curvature_radius: f64,
    /// Whether every stage boundary and the 360-degree seam are C0-continuous (always `true` when accepted).
    pub c0_continuous: bool,
    /// Whether every stage boundary and the 360-degree seam are C1-continuous in `dR/dtheta`.
    pub c1_continuous: bool,
    /// Per-stage kinematic reports in input order.
    pub stages: Vec<StageKinematics>,
    /// Exact pitch-curve points `[x, y]` around `[0, 2*pi)` without duplicating the closing point.
    pub pitch_points: Vec<[f64; 2]>,
    /// Exact cam surface points `[x, y]` around `[0, 2*pi)` without duplicating the closing point.
    pub profile_points: Vec<[f64; 2]>,
    /// Open exact cam surface curves, one per smooth segment (each stage plus any concave roller
    /// fillet arc), with consecutive curves sharing their exact endpoint coordinates so C0 cams
    /// retain sharp corners without spline ringing.
    pub segment_curves: Vec<Vec<[f64; 2]>>,
}

/// Evaluate `(s, ds/dtheta, d2s/dtheta2)` for a stage at normalized position `u in [0, 1]`.
#[must_use]
pub fn evaluate_stage(stage: &CamStage, u: f64) -> (f64, f64, f64) {
    let beta = stage.sweep_deg.to_radians();
    let h = stage.end_lift - stage.start_lift;
    // No lift is a dwell whatever the law: its rate is 0 over any sweep, not 0 / 0 over one
    // whose square underflows.
    if h == 0.0 {
        return (stage.start_lift, 0.0, 0.0);
    }
    match stage.law {
        LiftLaw::Dwell => (stage.start_lift, 0.0, 0.0),
        LiftLaw::Linear => (stage.start_lift + h * u, h / beta, 0.0),
        LiftLaw::Harmonic => {
            let arg = PI * u;
            let s = stage.start_lift + 0.5 * h * (1.0 - arg.det_cos());
            let s_p = (0.5 * PI * h / beta) * arg.det_sin();
            let s_pp = (0.5 * PI * PI * h / (beta * beta)) * arg.det_cos();
            (s, s_p, s_pp)
        }
        LiftLaw::Cycloidal => {
            let arg = TAU * u;
            let s = stage.start_lift + h * (u - arg.det_sin() / TAU);
            let s_p = (h / beta) * (1.0 - arg.det_cos());
            let s_pp = (TAU * h / (beta * beta)) * arg.det_sin();
            (s, s_p, s_pp)
        }
    }
}

/// [`evaluate_stage`] for stage `idx` of a plan, refused where the stage's sweep is too small for
/// its lift: the rate is the lift over the sweep and the acceleration that over the sweep again,
/// so both are numbers at every `u` or at none.
fn finite_stage(stage: &CamStage, idx: usize, u: f64) -> Result<(f64, f64, f64), CamRefusal> {
    let (s, s_p, s_pp) = evaluate_stage(stage, u);
    if s_p.is_finite() && s_pp.is_finite() { Ok((s, s_p, s_pp)) } else { Err(CamRefusal::SweepTooSmall { stage: idx, sweep_deg: stage.sweep_deg }) }
}

/// Pitch-curve point and roller-follower offset cam surface point at angle `theta` (radians).
fn evaluate_point(theta: f64, base_radius: f64, roller_radius: f64, s: f64, s_prime: f64) -> ([f64; 2], [f64; 2], [f64; 2]) {
    let r_p = base_radius + roller_radius + s;
    let (sin_t, cos_t) = theta.det_sin_cos();
    let pitch = [r_p * cos_t, r_p * sin_t];
    let speed = r_p.det_hypot(s_prime);
    let normal = if speed > 0.0 { [(r_p * cos_t + s_prime * sin_t) / speed, (r_p * sin_t - s_prime * cos_t) / speed] } else { [cos_t, sin_t] };
    let cam = [pitch[0] - roller_radius * normal[0], pitch[1] - roller_radius * normal[1]];
    (pitch, cam, normal)
}

/// The stage `deg` degrees falls in, of stages starting at `starts` (degrees), over a turn of
/// `turn` degrees (their sweeps' total), any turn: its index and the angle into the turn.
fn stage_at(starts: &[f64], turn: f64, deg: f64) -> (usize, f64) {
    let deg = deg.rem_euclid(turn);
    (starts.iter().rposition(|start| *start <= deg).unwrap_or(0), deg)
}

/// The roller's centre on the pitch curve and the profile point it touches at `deg` degrees (any
/// turn), as the profile is generated ([`evaluate_point`]).
fn roller_at(spec: &CamSpec, starts: &[f64], turn: f64, deg: f64) -> Option<([f64; 2], [f64; 2])> {
    let (idx, deg) = stage_at(starts, turn, deg);
    let (stage, start) = (spec.stages.get(idx)?, starts.get(idx)?);
    let u = ((deg - start) / stage.sweep_deg).clamp(0.0, 1.0);
    let (s, s_p, _) = evaluate_stage(stage, u);
    let (pitch, cam, _) = evaluate_point(deg.to_radians(), spec.base_radius, spec.roller_radius, s, s_p);
    Some((pitch, cam))
}

/// Refuse a roller that, at some position, cuts into the profile it rides elsewhere: every
/// profile point must lie at least the roller's radius from every roller centre on the pitch
/// curve, not only from its own (cad-geom's [`rolling_circle_cut`], at `steps` positions per
/// stage). A cut within a sample of a profile point's own position is the curvature's, which the
/// undercut check above has already refused. The margin is what the planner already lets pass as
/// no step: twice the lift tolerance between stages, or the rounding of the cam's coordinates (64
/// units in the last place at its largest pitch radius `reach`) where that is more. A sound cam's
/// profile lies the roller's radius from its nearest centre to rounding.
fn check_roller_clearance(spec: &CamSpec, starts: &[f64], turn: f64, steps: usize, reach: f64) -> Result<(), CamRefusal> {
    let r = spec.roller_radius;
    let mut params = Vec::new();
    for (idx, st) in spec.stages.iter().enumerate() {
        let start = starts.get(idx).copied().unwrap_or(0.0);
        for k in 0..steps {
            params.push(start + k as f64 / steps as f64 * st.sweep_deg);
        }
    }
    let centre = |deg: f64| roller_at(spec, starts, turn, deg).map(|(pitch, _)| pitch);
    let contact = |deg: f64| roller_at(spec, starts, turn, deg).map(|(_, cam)| cam);
    let margin = (2.0 * LIFT_TOL_MM).max(64.0 * f64::EPSILON * reach.abs());
    match rolling_circle_cut(&centre, &contact, turn, &params, r, margin) {
        Some(cut) => {
            let (stage, angle_deg) = stage_at(starts, turn, cut.centre_at);
            let (_, profile_angle_deg) = stage_at(starts, turn, cut.contact_at);
            Err(CamRefusal::RollerCutsProfile { stage, angle_deg, profile_angle_deg, clearance: cut.clearance, roller_radius: r })
        }
        None => Ok(()),
    }
}

/// Plan a parametric radial lift cam: validate inputs, verify continuity and non-undercutting,
/// compute analytical kinematics, and sample exact pitch and offset cam surface curves.
///
/// # Errors
/// Returns [`CamRefusal`] for non-finite or out-of-range inputs, open or mismatched stage sweeps,
/// C0 lift gaps, non-positive cam radii, roller undercutting, or a roller that cuts into the
/// profile it rides elsewhere (a lobe narrower than the roller).
pub fn plan(spec: &CamSpec) -> Result<CamPlan, CamRefusal> {
    if !spec.base_radius.is_finite() || spec.base_radius <= 0.0 || spec.base_radius > MAX_RADIUS {
        return Err(CamRefusal::InvalidBaseRadius(spec.base_radius));
    }
    if !spec.roller_radius.is_finite() || spec.roller_radius < 0.0 || spec.roller_radius > MAX_RADIUS {
        return Err(CamRefusal::InvalidRollerRadius(spec.roller_radius));
    }
    if spec.stages.is_empty() {
        return Err(CamRefusal::EmptyStages);
    }
    if spec.stages.len() > MAX_STAGES {
        return Err(CamRefusal::TooManyStages(spec.stages.len()));
    }
    if !(MIN_SAMPLES_PER_STAGE..=MAX_SAMPLES_PER_STAGE).contains(&spec.samples_per_stage) {
        return Err(CamRefusal::InvalidSamplesPerStage(spec.samples_per_stage));
    }
    let total_samples = spec.stages.len().saturating_mul(spec.samples_per_stage);
    if total_samples > MAX_TOTAL_SAMPLES {
        return Err(CamRefusal::TooManySamples(total_samples));
    }

    let mut total_sweep_deg = 0.0_f64;
    let mut start_angles_deg = Vec::new();
    for (idx, st) in spec.stages.iter().enumerate() {
        if !st.sweep_deg.is_finite() || st.sweep_deg <= 0.0 || st.sweep_deg > 360.0 + SWEEP_TOL_DEG {
            return Err(CamRefusal::InvalidStageSweep { stage: idx, sweep_deg: st.sweep_deg });
        }
        if !st.start_lift.is_finite() || !st.end_lift.is_finite() || st.start_lift.abs() > MAX_RADIUS || st.end_lift.abs() > MAX_RADIUS {
            return Err(CamRefusal::InvalidStageLift { stage: idx, start_lift: st.start_lift, end_lift: st.end_lift });
        }
        if st.law == LiftLaw::Dwell && (st.end_lift - st.start_lift).abs() > LIFT_TOL_MM {
            return Err(CamRefusal::DwellLiftChanged { stage: idx, start_lift: st.start_lift, end_lift: st.end_lift });
        }
        start_angles_deg.push(total_sweep_deg);
        total_sweep_deg += st.sweep_deg;
    }
    if (total_sweep_deg - 360.0).abs() > SWEEP_TOL_DEG {
        return Err(CamRefusal::TotalSweepNotFullCircle { total_sweep_deg });
    }

    // Check C0 lift continuity between consecutive stages and around the 360-degree seam.
    for (idx, window) in spec.stages.windows(2).enumerate() {
        if let (Some(prev), Some(next)) = (window.first(), window.get(1))
            && (next.start_lift - prev.end_lift).abs() > LIFT_TOL_MM
        {
            return Err(CamRefusal::StageGap { stage: idx + 1, prev_end_lift: prev.end_lift, next_start_lift: next.start_lift });
        }
    }
    if let (Some(first), Some(last)) = (spec.stages.first(), spec.stages.last())
        && (last.end_lift - first.start_lift).abs() > LIFT_TOL_MM
    {
        return Err(CamRefusal::ClosureGap { first_start_lift: first.start_lift, last_end_lift: last.end_lift });
    }

    // Check boundary C1 continuity and detect convex corner undercuts for roller followers.
    let n_stages = spec.stages.len();
    let mut c1_entries = Vec::new();
    let mut all_c1 = true;
    for (idx, st) in spec.stages.iter().enumerate() {
        let prev_idx = if idx == 0 { n_stages - 1 } else { idx - 1 };
        let Some(prev) = spec.stages.get(prev_idx) else {
            return Err(CamRefusal::EmptyStages);
        };
        let (_, v_prev, _) = finite_stage(prev, prev_idx, 1.0)?;
        let (_, v_curr, _) = finite_stage(st, idx, 0.0)?;
        let entry_c1 = (v_curr - v_prev).abs() <= SLOPE_TOL_MM_PER_RAD;
        if !entry_c1 {
            all_c1 = false;
            // For a roller follower (r_f > 0), a negative slope jump (v_curr < v_prev) is a
            // zero-radius convex corner on the pitch curve, which causes undercutting.
            if spec.roller_radius > 0.0 && v_curr < v_prev - SLOPE_TOL_MM_PER_RAD {
                let angle_deg = start_angles_deg.get(idx).copied().unwrap_or(0.0);
                return Err(CamRefusal::Undercut { stage: idx, angle_deg, min_curvature_radius: 0.0, roller_radius: spec.roller_radius });
            }
        }
        c1_entries.push(entry_c1);
    }

    // Evaluate kinematics densely and check curvature/undercutting across every stage.
    let check_steps = spec.samples_per_stage.max(72);
    let mut max_lift = f64::NEG_INFINITY;
    let mut min_lift = f64::INFINITY;
    let mut global_max_lever = 0.0_f64;
    let mut global_max_pressure = 0.0_f64;
    let mut global_min_curvature = f64::INFINITY;
    let mut stage_reports = Vec::new();

    for (idx, st) in spec.stages.iter().enumerate() {
        let start_deg = start_angles_deg.get(idx).copied().unwrap_or(0.0);
        let end_deg = start_deg + st.sweep_deg;
        let mut stage_max_lever = 0.0_f64;
        let mut stage_max_pressure = 0.0_f64;
        let mut stage_min_curv: Option<f64> = None;

        for k in 0..=check_steps {
            let u = k as f64 / check_steps as f64;
            let angle_deg = start_deg + u * st.sweep_deg;
            let (s, s_p, s_pp) = finite_stage(st, idx, u)?;
            let cam_r = spec.base_radius + s;
            if !cam_r.is_finite() || cam_r <= MIN_CAM_RADIUS {
                return Err(CamRefusal::NonPositiveRadius { stage: idx, angle_deg, cam_radius: cam_r });
            }
            max_lift = max_lift.max(s);
            min_lift = min_lift.min(s);

            let r_p = cam_r + spec.roller_radius;
            let lever = s_p.abs();
            let pressure_deg = (lever / r_p).det_atan().to_degrees();
            stage_max_lever = stage_max_lever.max(lever);
            stage_max_pressure = stage_max_pressure.max(pressure_deg);

            // Pitch-curve signed radius of curvature (Norton eq. 6.9):
            // rho_p = (R_p^2 + R_p'^2)^(3/2) / (R_p^2 + 2 R_p'^2 - R_p R_p'').
            let r_sq = r_p * r_p;
            let sp_sq = s_p * s_p;
            let denom = r_sq + 2.0 * sp_sq - r_p * s_pp;
            if denom > 1e-12 {
                let speed = (r_sq + sp_sq).sqrt();
                let rho = (speed * speed * speed) / denom;
                // A finite rate can still be too large to cube.
                if !rho.is_finite() {
                    return Err(CamRefusal::SweepTooSmall { stage: idx, sweep_deg: st.sweep_deg });
                }
                stage_min_curv = Some(stage_min_curv.map_or(rho, |cur| cur.min(rho)));
                global_min_curvature = global_min_curvature.min(rho);
                if spec.roller_radius > 0.0 && rho <= spec.roller_radius + UNDERCUT_MARGIN_MM {
                    return Err(CamRefusal::Undercut { stage: idx, angle_deg, min_curvature_radius: rho, roller_radius: spec.roller_radius });
                }
            }
        }

        global_max_lever = global_max_lever.max(stage_max_lever);
        global_max_pressure = global_max_pressure.max(stage_max_pressure);
        let c1_entry = c1_entries.get(idx).copied().unwrap_or(true);
        stage_reports.push(StageKinematics {
            law: st.law,
            start_angle_deg: start_deg,
            end_angle_deg: end_deg,
            start_lift: st.start_lift,
            end_lift: st.end_lift,
            max_lever_radius: stage_max_lever,
            max_pressure_angle_deg: stage_max_pressure,
            min_curvature_radius: stage_min_curv,
            c1_entry,
        });
    }

    if !global_min_curvature.is_finite() {
        global_min_curvature = spec.base_radius + spec.roller_radius;
    }

    // The curvature check above is made point by point, so it cannot see the roller, riding one
    // flank of a lobe narrower than itself, cut into the other flank: the profile then crosses
    // itself and builds as several bodies (#30842).
    if spec.roller_radius > 0.0 {
        let reach = spec.base_radius + spec.roller_radius + max_lift;
        check_roller_clearance(spec, &start_angles_deg, total_sweep_deg, check_steps, reach)?;
    }

    // Generate exact sampled pitch curve, overall cam profile, and per-segment open curves.
    let mut pitch_points = Vec::new();
    let mut profile_points = Vec::new();
    let mut segment_curves: Vec<Vec<[f64; 2]>> = Vec::new();

    for (idx, st) in spec.stages.iter().enumerate() {
        let start_deg = start_angles_deg.get(idx).copied().unwrap_or(0.0);
        let theta_start = start_deg.to_radians();

        // If a roller follower crosses a concave C1 corner (v_curr > v_prev), bridge the two
        // contact points along the circular arc of radius roller_radius centered at pitch(theta).
        let entry_c1 = c1_entries.get(idx).copied().unwrap_or(true);
        if !entry_c1 && spec.roller_radius > 0.0 {
            let prev_idx = if idx == 0 { n_stages - 1 } else { idx - 1 };
            if let Some(prev) = spec.stages.get(prev_idx) {
                let (s_prev, v_prev, _) = evaluate_stage(prev, 1.0);
                let (s_curr, v_curr, _) = evaluate_stage(st, 0.0);
                let (pitch_pt, _, n_prev) = evaluate_point(theta_start, spec.base_radius, spec.roller_radius, s_prev, v_prev);
                let (_, _, n_curr) = evaluate_point(theta_start, spec.base_radius, spec.roller_radius, s_curr, v_curr);
                let a0 = (-n_prev[1]).det_atan2(-n_prev[0]);
                let mut a1 = (-n_curr[1]).det_atan2(-n_curr[0]);
                while a1 - a0 > PI {
                    a1 -= TAU;
                }
                while a1 - a0 < -PI {
                    a1 += TAU;
                }
                let mut fillet = Vec::new();
                for k in 0..=CONCAVE_FILLET_STEPS {
                    let frac = k as f64 / CONCAVE_FILLET_STEPS as f64;
                    let ang = a0 + frac * (a1 - a0);
                    let (sa, ca) = ang.det_sin_cos();
                    let pt = [pitch_pt[0] + spec.roller_radius * ca, pitch_pt[1] + spec.roller_radius * sa];
                    fillet.push(pt);
                    if k < CONCAVE_FILLET_STEPS {
                        profile_points.push(pt);
                    }
                }
                segment_curves.push(fillet);
            }
        }

        let mut seg_pts = Vec::new();
        for k in 0..=spec.samples_per_stage {
            let u = k as f64 / spec.samples_per_stage as f64;
            let theta = (start_deg + u * st.sweep_deg).to_radians();
            let (s, s_p, _) = evaluate_stage(st, u);
            let (pitch, cam, _) = evaluate_point(theta, spec.base_radius, spec.roller_radius, s, s_p);
            seg_pts.push(cam);
            if k < spec.samples_per_stage {
                pitch_points.push(pitch);
                profile_points.push(cam);
            }
        }
        segment_curves.push(seg_pts);
    }

    // Ensure exact coordinate closure between the final segment's last point and the first
    // segment's first point (eliminates trig rounding at 0 vs 2*pi).
    if let (Some(first_pt), Some(last_seg)) = (segment_curves.first().and_then(|s| s.first()).copied(), segment_curves.last_mut())
        && let Some(last_pt) = last_seg.last_mut()
    {
        *last_pt = first_pt;
    }

    Ok(CamPlan {
        base_radius: spec.base_radius,
        roller_radius: spec.roller_radius,
        max_lift,
        min_lift,
        max_lever_radius: global_max_lever,
        max_pressure_angle_deg: global_max_pressure,
        min_curvature_radius: global_min_curvature,
        c0_continuous: true,
        c1_continuous: all_c1,
        stages: stage_reports,
        pitch_points,
        profile_points,
        segment_curves,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn standard_harmonic_cam(roller_radius: f64) -> CamSpec {
        CamSpec {
            base_radius: 25.0,
            roller_radius,
            stages: vec![
                CamStage { law: LiftLaw::Dwell, sweep_deg: 90.0, start_lift: 0.0, end_lift: 0.0 },
                CamStage { law: LiftLaw::Harmonic, sweep_deg: 90.0, start_lift: 0.0, end_lift: 10.0 },
                CamStage { law: LiftLaw::Dwell, sweep_deg: 90.0, start_lift: 10.0, end_lift: 10.0 },
                CamStage { law: LiftLaw::Harmonic, sweep_deg: 90.0, start_lift: 10.0, end_lift: 0.0 },
            ],
            samples_per_stage: 36,
        }
    }

    #[test]
    fn pure_dwell_offset_matches_base_circle_exactly() {
        let spec = CamSpec {
            base_radius: 20.0,
            roller_radius: 5.0,
            stages: vec![CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0, start_lift: 0.0, end_lift: 0.0 }],
            samples_per_stage: 36,
        };
        let p = plan(&spec).expect("pure dwell cam");
        assert!(p.c0_continuous);
        assert!(p.c1_continuous);
        assert!(p.max_lever_radius.abs() < 1e-12);
        assert!(p.max_pressure_angle_deg.abs() < 1e-12);
        assert!((p.min_curvature_radius - 25.0).abs() < 1e-12);
        for pt in &p.profile_points {
            let r = pt[0].det_hypot(pt[1]);
            assert!((r - 20.0).abs() < 1e-12, "cam radius {r} != 20");
        }
        for pt in &p.pitch_points {
            let r = pt[0].det_hypot(pt[1]);
            assert!((r - 25.0).abs() < 1e-12, "pitch radius {r} != 25");
        }
    }

    #[test]
    fn harmonic_and_cycloidal_lever_radius_and_pressure_angle_match_textbook() {
        // Harmonic rise h = 10 mm over beta = pi/2: max |dR/dtheta| = pi*h/(2*beta) = 10 mm/rad.
        let p = plan(&standard_harmonic_cam(4.0)).expect("harmonic cam");
        assert!(p.c1_continuous);
        assert!((p.max_lever_radius - 10.0).abs() < 1e-3, "got {}", p.max_lever_radius);
        // At midpoint u = 0.5 of rise, R_p = 25 + 4 + 5 = 34, R' = 10 -> phi >= atan(10/34).
        let phi_mid = (10.0_f64 / 34.0).det_atan().to_degrees();
        assert!(p.max_pressure_angle_deg >= phi_mid - 1e-3, "max pressure {} < midpoint {}", p.max_pressure_angle_deg, phi_mid);

        // Cycloidal rise h = 12 mm over beta = pi/2: max |dR/dtheta| = 2*h/beta = 48/pi mm/rad.
        let cyc = CamSpec {
            base_radius: 30.0,
            roller_radius: 5.0,
            stages: vec![
                CamStage { law: LiftLaw::Cycloidal, sweep_deg: 90.0, start_lift: 0.0, end_lift: 12.0 },
                CamStage { law: LiftLaw::Dwell, sweep_deg: 90.0, start_lift: 12.0, end_lift: 12.0 },
                CamStage { law: LiftLaw::Cycloidal, sweep_deg: 90.0, start_lift: 12.0, end_lift: 0.0 },
                CamStage { law: LiftLaw::Dwell, sweep_deg: 90.0, start_lift: 0.0, end_lift: 0.0 },
            ],
            samples_per_stage: 36,
        };
        let cp = plan(&cyc).expect("cycloidal cam");
        assert!(cp.c1_continuous);
        let want_lever = 2.0 * 12.0 / (PI / 2.0);
        assert!((cp.max_lever_radius - want_lever).abs() < 1e-3, "got {} want {want_lever}", cp.max_lever_radius);
    }

    #[test]
    fn linear_spiral_cam_reports_exact_constant_lever_radius_and_c0_only() {
        let spec = CamSpec {
            base_radius: 20.0,
            roller_radius: 0.0,
            stages: vec![
                CamStage { law: LiftLaw::Linear, sweep_deg: 180.0, start_lift: 0.0, end_lift: 10.0 },
                CamStage { law: LiftLaw::Linear, sweep_deg: 180.0, start_lift: 10.0, end_lift: 0.0 },
            ],
            samples_per_stage: 36,
        };
        let p = plan(&spec).expect("linear spiral cam");
        assert!(p.c0_continuous);
        assert!(!p.c1_continuous);
        let want_lever = 10.0 / PI;
        assert!((p.max_lever_radius - want_lever).abs() < 1e-12);
        // Max pressure angle occurs at smallest R = 20 mm: atan((10/pi)/20).
        let want_phi = (want_lever / 20.0).det_atan().to_degrees();
        assert!((p.max_pressure_angle_deg - want_phi).abs() < 1e-9);
    }

    #[test]
    fn roller_undercutting_is_refused() {
        // Large lift over narrow sweep with an oversized roller causes rho_p <= r_f.
        let spec = CamSpec {
            base_radius: 10.0,
            roller_radius: 20.0,
            stages: vec![
                CamStage { law: LiftLaw::Harmonic, sweep_deg: 60.0, start_lift: 0.0, end_lift: 15.0 },
                CamStage { law: LiftLaw::Harmonic, sweep_deg: 60.0, start_lift: 15.0, end_lift: 0.0 },
                CamStage { law: LiftLaw::Dwell, sweep_deg: 240.0, start_lift: 0.0, end_lift: 0.0 },
            ],
            samples_per_stage: 36,
        };
        let err = plan(&spec).expect_err("must refuse undercut");
        assert!(matches!(err, CamRefusal::Undercut { .. }), "got {err:?}");
    }

    /// A lobe narrower than its roller (#30842): riding one flank, the roller cuts into the other,
    /// and the profile crossed itself and built three bodies. Base 10, roller 10, a cycloidal
    /// rise of 150 over 25 degrees and back over 25: at the lobe's top the pitch curve is 170 mm
    /// out, and the lobe's two flanks pass within the roller's 10 mm of each other. Also base 1,
    /// roller 10, harmonic 100 over 50 degrees each way, and the same with a 3.6 mm roller, whose
    /// cut (the roller at one end of the lobe within 3.43 mm of the profile it touches at the
    /// other) falls between the samples. Each is refused, the roller on one flank of the lobe and
    /// the profile point it cuts on the other, less than the roller's radius apart as the profile
    /// is generated. The same lobes with a knife-edge follower (no roller) have nothing to cut and
    /// plan. On the first lobe the flanks first touch at a roller of 6.7326 mm (found on a dense
    /// grid of roller positions and profile points, apart from this check): a 6.7 mm roller plans,
    /// a 6.8 mm one is refused, and neither is the curvature check's (its least radius about 10.97
    /// mm for both).
    #[test]
    fn a_lobe_narrower_than_the_roller_is_refused() {
        let lobe = |base_radius: f64, roller_radius: f64, law: LiftLaw, sweep_deg: f64, lift: f64| CamSpec {
            base_radius,
            roller_radius,
            stages: vec![
                CamStage { law, sweep_deg, start_lift: 0.0, end_lift: lift },
                CamStage { law, sweep_deg, start_lift: lift, end_lift: 0.0 },
                CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0 - 2.0 * sweep_deg, start_lift: 0.0, end_lift: 0.0 },
            ],
            samples_per_stage: DEFAULT_SAMPLES_PER_STAGE,
        };
        // Where the roller is, and the profile point, at an angle on the lobe's flanks.
        let on_lobe = |spec: &CamSpec, deg: f64| {
            let (idx, u) = if deg < spec.stages[0].sweep_deg { (0, deg) } else { (1, deg - spec.stages[0].sweep_deg) };
            let stage = &spec.stages[idx];
            let (s, s_p, _) = evaluate_stage(stage, u / stage.sweep_deg);
            let (pitch, cam, _) = evaluate_point(deg.to_radians(), spec.base_radius, spec.roller_radius, s, s_p);
            (idx, pitch, cam)
        };
        for spec in [
            lobe(10.0, 10.0, LiftLaw::Cycloidal, 25.0, 150.0),
            lobe(1.0, 10.0, LiftLaw::Harmonic, 50.0, 100.0),
            lobe(1.0, 3.6, LiftLaw::Harmonic, 50.0, 100.0),
        ] {
            let width = 2.0 * spec.stages[0].sweep_deg;
            match plan(&spec) {
                Err(CamRefusal::RollerCutsProfile { stage, angle_deg, profile_angle_deg, clearance, roller_radius }) => {
                    assert!(angle_deg < width && profile_angle_deg < width, "{spec:?}: at {angle_deg} cuts {profile_angle_deg}");
                    let (flank, centre, _) = on_lobe(&spec, angle_deg);
                    let (cut_flank, _, point) = on_lobe(&spec, profile_angle_deg);
                    assert!(flank == stage && cut_flank != flank, "{spec:?}: at {angle_deg} cuts {profile_angle_deg} on the same flank");
                    let apart = (point[0] - centre[0]).det_hypot(point[1] - centre[1]);
                    assert!((apart - clearance).abs() < 1e-9, "{spec:?}: reported {clearance}, measured {apart}");
                    assert!(clearance < roller_radius - UNDERCUT_MARGIN_MM && roller_radius == spec.roller_radius, "{spec:?}: {clearance}");
                }
                other => panic!("{spec:?}: expected the lobe refused for its roller, got {other:?}"),
            }
            let knife = CamSpec { roller_radius: 0.0, ..spec.clone() };
            assert!(plan(&knife).is_ok(), "{knife:?}");
        }
        let clear = lobe(10.0, 6.7, LiftLaw::Cycloidal, 25.0, 150.0);
        assert!(plan(&clear).is_ok(), "{clear:?}");
        let touching = lobe(10.0, 6.8, LiftLaw::Cycloidal, 25.0, 150.0);
        let refusal = plan(&touching).unwrap_err();
        assert!(matches!(refusal, CamRefusal::RollerCutsProfile { .. }), "{touching:?}");
        // Both angles carry the sign, as text a person reads does.
        let text = refusal.to_string();
        assert!(text.matches('°').count() == 2 && !text.contains(" deg"), "{text}");
    }

    #[test]
    fn hostile_cam_inputs_are_refused_without_panicking() {
        let base_stage = CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0, start_lift: 0.0, end_lift: 0.0 };
        for spec in [
            CamSpec { base_radius: 0.0, roller_radius: 0.0, stages: vec![base_stage], samples_per_stage: 36 },
            CamSpec { base_radius: f64::NAN, roller_radius: 0.0, stages: vec![base_stage], samples_per_stage: 36 },
            CamSpec { base_radius: 20.0, roller_radius: -1.0, stages: vec![base_stage], samples_per_stage: 36 },
            CamSpec { base_radius: 20.0, roller_radius: 0.0, stages: vec![], samples_per_stage: 36 },
            CamSpec {
                base_radius: 20.0,
                roller_radius: 0.0,
                stages: vec![CamStage { law: LiftLaw::Dwell, sweep_deg: 180.0, start_lift: 0.0, end_lift: 0.0 }],
                samples_per_stage: 36,
            },
            CamSpec {
                base_radius: 20.0,
                roller_radius: 0.0,
                stages: vec![CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0, start_lift: 0.0, end_lift: 5.0 }],
                samples_per_stage: 36,
            },
            CamSpec {
                base_radius: 10.0,
                roller_radius: 0.0,
                stages: vec![CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0, start_lift: -12.0, end_lift: -12.0 }],
                samples_per_stage: 36,
            },
        ] {
            assert!(plan(&spec).is_err(), "expected error for {spec:?}");
        }
    }

    #[test]
    fn a_sweep_too_small_for_its_lift_is_refused_not_planned_with_nans() {
        // A stage's rate is its lift over its sweep in radians, its acceleration that over the
        // sweep again, and the curvature radius takes the rate cubed. At these sweeps one of
        // them is more than a double holds: 5 / 0 where the sweep in radians rounds to nothing,
        // h / β² at 1e-160 degrees, the cube at 1e-120.
        for (law, sweep_deg) in [
            (LiftLaw::Linear, 1e-320),
            (LiftLaw::Linear, 5e-324),
            (LiftLaw::Linear, 1e-120),
            (LiftLaw::Harmonic, f64::MIN_POSITIVE),
            (LiftLaw::Harmonic, 1e-160),
            (LiftLaw::Cycloidal, 1e-160),
        ] {
            let spec = CamSpec {
                base_radius: 20.0,
                roller_radius: 0.0,
                stages: vec![
                    CamStage { law, sweep_deg, start_lift: 0.0, end_lift: 5.0 },
                    CamStage { law: LiftLaw::Linear, sweep_deg: 360.0, start_lift: 5.0, end_lift: 0.0 },
                ],
                samples_per_stage: 36,
            };
            match plan(&spec) {
                Err(CamRefusal::SweepTooSmall { stage: 0, .. }) => {}
                other => panic!("{law:?} over {sweep_deg:e} deg must be refused for its sweep, got {other:?}"),
            }
        }
        // A stage of no lift has no rate to overflow: it is a dwell over any sweep, here one
        // whose square underflows to 0.
        for law in [LiftLaw::Linear, LiftLaw::Harmonic, LiftLaw::Cycloidal] {
            let flat = CamSpec {
                base_radius: 20.0,
                roller_radius: 0.0,
                stages: vec![
                    CamStage { law, sweep_deg: 1e-170, start_lift: 0.0, end_lift: 0.0 },
                    CamStage { law: LiftLaw::Dwell, sweep_deg: 360.0, start_lift: 0.0, end_lift: 0.0 },
                ],
                samples_per_stage: 36,
            };
            let p = plan(&flat).unwrap_or_else(|e| panic!("{law:?} with no lift is a dwell, refused: {e}"));
            assert!(p.max_lever_radius == 0.0 && p.profile_points.iter().all(|q| (q[0].det_hypot(q[1]) - 20.0).abs() < 1e-12), "{p:?}");
        }
        // A narrow stage whose numbers are finite is planned as before.
        let narrow = CamSpec {
            base_radius: 20.0,
            roller_radius: 0.0,
            stages: vec![
                CamStage { law: LiftLaw::Linear, sweep_deg: 1e-3, start_lift: 0.0, end_lift: 5.0 },
                CamStage { law: LiftLaw::Linear, sweep_deg: 359.999, start_lift: 5.0, end_lift: 0.0 },
            ],
            samples_per_stage: 36,
        };
        let p = plan(&narrow).expect("a thousandth of a degree is a sweep");
        assert!(p.max_lever_radius.is_finite() && p.min_curvature_radius.is_finite(), "{p:?}");
        assert!(p.profile_points.iter().all(|q| q[0].is_finite() && q[1].is_finite()));
        assert!(p.stages.iter().all(|s| s.min_curvature_radius.is_none_or(f64::is_finite)));
    }
}
