//! Time stepping: classical Runge–Kutta 4 with a fixed step, or Dormand–Prince 5(4) with an
//! embedded error estimate, each followed by projection onto the joints (positions, then
//! velocities), landing on every output sample.
//!
//! The velocity projection is also where a rigid stop meets a value that reaches it: each such
//! arrival is an impact, recorded with the speed it had when it reached the limit (found from the
//! step's start) and the kinetic energy it lost, which is counted as dissipated. A value that
//! rests on a limit is met again only after it has left it.

use crate::endstop::{Bound, Impact, ImpactOn, MAX_IMPACTS};
use crate::model::{Integrator, MAX_MAGNITUDE, MAX_STEPS, Model, Profile, Settings};
use crate::system::{StopPush, System};
use crate::{DynamicsError, Result, Sample, Stats, Trajectory};
use solidcraft_math::det::DetMath;

mod events;

/// Dormand–Prince 5(4) tableau: nodes, stage weights, fifth-order weights and the difference
/// between the fifth- and fourth-order weights (the error estimate).
const DP_C: [f64; 7] = [0.0, 1.0 / 5.0, 3.0 / 10.0, 4.0 / 5.0, 8.0 / 9.0, 1.0, 1.0];
const DP_A: [[f64; 6]; 7] = [
    [0.0; 6],
    [1.0 / 5.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [3.0 / 40.0, 9.0 / 40.0, 0.0, 0.0, 0.0, 0.0],
    [44.0 / 45.0, -56.0 / 15.0, 32.0 / 9.0, 0.0, 0.0, 0.0],
    [19372.0 / 6561.0, -25360.0 / 2187.0, 64448.0 / 6561.0, -212.0 / 729.0, 0.0, 0.0],
    [9017.0 / 3168.0, -355.0 / 33.0, 46732.0 / 5247.0, 49.0 / 176.0, -5103.0 / 18656.0, 0.0],
    [35.0 / 384.0, 0.0, 500.0 / 1113.0, 125.0 / 192.0, -2187.0 / 6784.0, 11.0 / 84.0],
];
const DP_B: [f64; 7] = [35.0 / 384.0, 0.0, 500.0 / 1113.0, 125.0 / 192.0, -2187.0 / 6784.0, 11.0 / 84.0, 0.0];
const DP_E: [f64; 7] = [
    35.0 / 384.0 - 5179.0 / 57600.0,
    0.0,
    500.0 / 1113.0 - 7571.0 / 16695.0,
    125.0 / 192.0 - 393.0 / 640.0,
    -2187.0 / 6784.0 + 92097.0 / 339200.0,
    11.0 / 84.0 - 187.0 / 2100.0,
    -1.0 / 40.0,
];

/// A value reaching a rigid stop slower than this (rad/s or mm/s) is not an impact.
const MIN_IMPACT_SPEED: f64 = 1e-6;

/// A value within this (rad or mm) of a limit rests on it; one further inside has left it.
const REST_TOL: f64 = 1e-6;

/// `y + Σ k_i · w_i · h`.
fn combine(y: &[f64], ks: &[Vec<f64>], weights: &[f64], h: f64) -> Vec<f64> {
    let mut out = y.to_vec();
    for (k, w) in ks.iter().zip(weights) {
        if *w == 0.0 {
            continue;
        }
        for (o, d) in out.iter_mut().zip(k) {
            *o += h * w * d;
        }
    }
    out
}

fn at_time(e: DynamicsError, t: f64) -> DynamicsError {
    match e {
        DynamicsError::Singular { .. } => DynamicsError::Singular { time: t },
        DynamicsError::Diverged { .. } => DynamicsError::Diverged { time: t },
        other => other,
    }
}

/// The time after which a value `g0` (< 0) short of a limit, moving toward it at `r0` with the
/// acceleration `a0`, reaches it: the first root of `g0 + r0·τ + a0·τ²/2`.
fn arrival_time(g0: f64, r0: f64, a0: f64) -> Option<f64> {
    let d = r0 * r0 - 2.0 * a0 * g0;
    if !(d >= 0.0) {
        return None;
    }
    let den = r0 + d.sqrt();
    (den > 0.0).then(|| -2.0 * g0 / den).filter(|tau| tau.is_finite())
}

/// What a finished step met on the rigid stops, kept until the step is accepted.
#[derive(Default)]
struct Pending {
    /// Residual after position projection. Trial steps contribute only if accepted.
    residual: f64,
    /// The stop ends the value reached: (stop, end), the value rests on them from then on.
    touched: Vec<(usize, Bound)>,
    /// The impacts among them.
    hits: Vec<Impact>,
}

/// The next possible discontinuity of a prescribed speed or acceleration.
/// Walk only the drives, without copying or sorting all their tables.
fn next_drive_key(model: &Model, t: f64) -> f64 {
    model
        .drives
        .iter()
        .filter_map(|drive| match &drive.motion {
            Profile::Table { points } | Profile::Eased { points, .. } => points.get(points.partition_point(|p| p.0 <= t)).map(|p| p.0),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min)
}

struct Run<'a> {
    /// Integration stages see the inside of this segment, even at its endpoints.
    drive_segment: std::ops::Range<f64>,
    sys: &'a System,
    monitor: &'a mut dyn FnMut(f64, f64) -> bool,
    settings: &'a Settings,
    stats: Stats,
    /// What each impact did, as it is found.
    impacts: Vec<Impact>,
    /// The contact of each end-stop element under way (see `events.rs`).
    episodes: Vec<Option<events::Episode>>,
    /// Each rigid stop's ends (lower, upper): whether the value rests on it.
    resting: Vec<[bool; 2]>,
}

fn side(bound: Bound) -> usize {
    match bound {
        Bound::Min => 0,
        Bound::Max => 1,
    }
}

impl Run<'_> {
    fn deriv(&self, t: f64, y: &[f64]) -> Result<Vec<f64>> {
        // An RK stage at a key must use the derivative on the side being
        // integrated. Using the outgoing acceleration to finish the preceding
        // segment would add spurious motor work. Projection and sampling still
        // use the exact key time and the profile's usual reporting convention.
        let t = t.max(self.drive_segment.start.next_up()).min(self.drive_segment.end.next_down());
        self.sys.accelerations(t, y).map(|a| a.ydot)
    }

    /// Normalise, project and check a new state, reached from `prev` at `t0`.
    fn finish_step(&mut self, prev: &[f64], t0: f64, y: &mut [f64], t: f64) -> Result<Pending> {
        self.sys.normalize(y).map_err(|e| at_time(e, t))?;
        let mut pending = Pending::default();
        if self.settings.projection {
            pending = self.project(prev, t0, y, t)?;
        } else {
            pending.residual = self.sys.constraint_error(t, y);
        }
        self.sys.resync(y);
        if !y.iter().all(|x| x.is_finite() && x.abs() < MAX_MAGNITUDE) {
            return Err(DynamicsError::Diverged { time: t });
        }
        Ok(pending)
    }

    /// Projects `y` onto the joints (positions, then velocities), and records what the rigid
    /// stops the velocity projection meets took: `prev` is the state at `t0` it was stepped from.
    fn project(&mut self, prev: &[f64], t0: f64, y: &mut [f64], t: f64) -> Result<Pending> {
        let residual = self.sys.project_positions(t, y, self.settings.projection_tol).map_err(|e| at_time(e, t))?;
        let pushes = self.sys.project_velocities(t, y, &self.resting).map_err(|e| at_time(e, t))?;
        let arrivals: Vec<StopPush> =
            pushes.into_iter().filter(|p| !self.resting.get(p.stop).is_some_and(|r| r.get(side(p.bound)) == Some(&true))).collect();
        if arrivals.is_empty() {
            return Ok(Pending { residual, ..Pending::default() });
        }
        let (hits, absorbed) = self.rigid_impacts(prev, t0, t, &arrivals);
        self.sys.book_dissipated(y, absorbed);
        Ok(Pending { residual, touched: arrivals.iter().map(|p| (p.stop, p.bound)).collect(), hits })
    }

    /// The impacts of `arrivals`, met by the velocity projection of a step from `prev` at `t0` to
    /// `t1`, and the energy they took (µJ). Each stop's share of the energy the stops took in the
    /// projection, at the rate it took out, gives the inertia `m` it meets with the joints,
    /// drives and links holding (see `system/endstops.rs`): exactly the value's for a stop alone,
    /// and for stops coupled to each other a split whose sum is exactly their total, whatever
    /// the solve does with stops that repeat each other. The impact is that inertia
    /// arriving at the speed the value had on reaching the limit, found from the step's start,
    /// so it takes `m·v` and `½·m·v²`. An arrival too slow to be an impact still has its energy
    /// counted; a stop whose direction the other equations already fix (a driven value at the
    /// limit its drive is clamped to) meets nothing: no impact, no energy.
    fn rigid_impacts(&self, prev: &[f64], t0: f64, t1: f64, arrivals: &[StopPush]) -> (Vec<Impact>, f64) {
        let h = (t1 - t0).max(0.0);
        let ydot = self.sys.accelerations(t0, prev).ok().map(|a| a.ydot);
        let mut out = Vec::new();
        let mut absorbed = 0.0;
        for p in arrivals {
            let Some(own) = p.own_inertia else { continue };
            let start = ydot.as_ref().and_then(|yd| self.sys.rigid_motion(prev, yd, p.stop, p.bound));
            let (tau, speed) = match start {
                Some((g0, r0, a0)) if g0 < 0.0 => match arrival_time(g0, r0, a0) {
                    Some(tau) => {
                        let tau = tau.clamp(0.0, h);
                        (tau, r0 + a0 * tau)
                    }
                    // No arrival time to read a speed at: the speed the projection met is the record.
                    None => (h, p.rate),
                },
                Some((_, r0, _)) => (0.0, r0),
                None => (h, p.rate),
            };
            let speed = speed.max(0.0);
            // Below the smallest speed the share's ratio is noise: the stop's own inertia, the
            // others held.
            let inertia = if p.rate >= MIN_IMPACT_SPEED { p.share_inertia } else { own };
            let inertia = if inertia.is_finite() { inertia.max(0.0) } else { 0.0 };
            let energy = 0.5 * inertia * speed * speed;
            absorbed += energy;
            if !(speed >= MIN_IMPACT_SPEED) {
                continue;
            }
            out.push(Impact {
                time: t0 + tau,
                on: ImpactOn::Stop(p.stop),
                bound: p.bound,
                arrival_speed: speed,
                peak_force: None,
                impulse: Some(inertia * speed),
                absorbed_energy: energy,
                stroke_used: None,
                bottomed_out: false,
            });
        }
        (out, absorbed)
    }

    /// Takes in what an accepted step met on the rigid stops, and lets the value leave the limits
    /// it has moved away from.
    fn accept(&mut self, pending: Pending, y: &[f64], time: f64) -> Result<()> {
        if !(self.monitor)(time, pending.residual) {
            return Err(DynamicsError::Cancelled);
        }
        for (stop, bound) in pending.touched {
            if let Some(flag) = self.resting.get_mut(stop).and_then(|r| r.get_mut(side(bound))) {
                *flag = true;
            }
        }
        for hit in pending.hits {
            if self.impacts.len() < MAX_IMPACTS {
                self.impacts.push(hit);
            }
        }
        if self.resting.iter().any(|r| r.contains(&true)) {
            for (rest, sides) in self.resting.iter_mut().zip(self.sys.rigid_sides(y)) {
                for (on, (gap, _)) in rest.iter_mut().zip(sides) {
                    if gap < -REST_TOL {
                        *on = false;
                    }
                }
            }
        }
        Ok(())
    }

    /// The rigid stop ends a value rests on at the start: on the limit and not moving toward it,
    /// or past it (the start is put on it, which is not an impact).
    fn start_resting(&self, y: &[f64]) -> Vec<[bool; 2]> {
        self.sys.rigid_sides(y).into_iter().map(|sides| sides.map(|(gap, rate)| gap > 0.0 || (gap >= -REST_TOL && rate < MIN_IMPACT_SPEED))).collect()
    }

    fn count_step(&mut self, t: f64) -> Result<()> {
        if self.stats.steps + self.stats.rejected >= MAX_STEPS {
            return Err(DynamicsError::StepLimit { time: t });
        }
        Ok(())
    }

    fn rk4(&mut self, t: f64, y: &[f64], h: f64) -> Result<Vec<f64>> {
        let k1 = self.deriv(t, y)?;
        let k2 = self.deriv(t + 0.5 * h, &combine(y, std::slice::from_ref(&k1), &[0.5], h))?;
        let k3 = self.deriv(t + 0.5 * h, &combine(y, std::slice::from_ref(&k2), &[0.5], h))?;
        let k4 = self.deriv(t + h, &combine(y, std::slice::from_ref(&k3), &[1.0], h))?;
        Ok(combine(y, &[k1, k2, k3, k4], &[1.0 / 6.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0], h))
    }

    /// One Dormand–Prince step: the fifth-order state and the scaled error norm.
    fn dopri(&mut self, t: f64, y: &[f64], h: f64, rel_tol: f64, abs_tol: f64) -> Result<(Vec<f64>, f64)> {
        let mut ks: Vec<Vec<f64>> = Vec::with_capacity(7);
        for (a, c) in DP_A.iter().zip(DP_C).take(6) {
            let stage = combine(y, &ks, a, h);
            ks.push(self.deriv(t + c * h, &stage)?);
        }
        let y5 = combine(y, &ks, &DP_B, h);
        ks.push(self.deriv(t + h, &y5)?);
        let err = combine(&vec![0.0; y.len()], &ks, &DP_E, h);
        let n = y.len().max(1) as f64;
        let sum: f64 = err
            .iter()
            .zip(y.iter().zip(&y5))
            .map(|(e, (a, b))| {
                let scale = abs_tol + rel_tol * a.abs().max(b.abs());
                (e / scale).det_powi(2)
            })
            .sum();
        Ok((y5, (sum / n).sqrt()))
    }

    /// Advance `y` from `t` to `t_end` exactly.
    fn advance(&mut self, model: &Model, y: &mut Vec<f64>, t: &mut f64, t_end: f64, h_next: &mut f64) -> Result<()> {
        // Report the incoming speed at a final key, then start the next segment
        // at rest. Project the whole mechanism, including any coupled axes.
        if *t == self.drive_segment.start
            && model.drives.iter().any(|d| match &d.motion {
                Profile::Table { points } | Profile::Eased { points, .. } => points.last().is_some_and(|p| p.0 == *t) && d.motion.eval(*t).1 != 0.0,
                _ => false,
            })
        {
            self.sys.project_velocities(t.next_up(), y, &self.resting).map_err(|e| at_time(e, *t))?;
        }
        // With end-stop elements the steps stop at the instants a value reaches one (`events.rs`).
        if self.sys.stop_count() > 0 {
            return self.advance_stops(y, t, t_end, h_next);
        }
        let span = t_end - *t;
        let eps = 1e-12 * t_end.abs().max(1.0);
        match self.settings.integrator {
            Integrator::Rk4 { step } => {
                // Equal steps no longer than `step` that land on t_end.
                let n = (span / step).ceil().max(1.0) as usize;
                let h = span / n as f64;
                for k in 1..=n {
                    self.count_step(*t)?;
                    let t0 = *t;
                    // Keep the RK stages equally spaced. A rounded time difference
                    // perturbs sensitive closed loops. At a drive key project at
                    // the exact key time, before switching to the next segment.
                    let mut next = self.rk4(t0, y, h).map_err(|e| at_time(e, t0))?;
                    *t = if k == n && t_end == self.drive_segment.end { t_end } else { t0 + h };
                    let pending = self.finish_step(&y[..], t0, &mut next, *t)?;
                    *y = next;
                    self.stats.steps += 1;
                    self.accept(pending, y, *t)?;
                }
                *t = t_end;
            }
            Integrator::Adaptive { rel_tol, abs_tol, min_step, max_step } => {
                while t_end - *t > eps {
                    self.count_step(*t)?;
                    let remaining = t_end - *t;
                    let h = h_next.clamp(min_step, max_step).min(remaining);
                    let (mut next, err) = self.dopri(*t, y, h, rel_tol, abs_tol).map_err(|e| at_time(e, *t))?;
                    // The usual controller: 0.9·err^(−1/5), within [0.2, 5].
                    let factor = if err > 0.0 { (0.9 * err.det_powf(-0.2)).clamp(0.2, 5.0) } else { 5.0 };
                    if err <= 1.0 {
                        let landed = h >= remaining;
                        let t0 = *t;
                        *t = if landed { t_end } else { *t + h };
                        let pending = self.finish_step(&y[..], t0, &mut next, *t)?;
                        *y = next;
                        self.stats.steps += 1;
                        self.accept(pending, y, *t)?;
                        // Keep the step chosen before a shortened landing step.
                        if !landed || factor < 1.0 {
                            *h_next = h * factor;
                        }
                    } else {
                        self.stats.rejected += 1;
                        if h <= min_step * (1.0 + 1e-9) {
                            return Err(DynamicsError::StepTooSmall { time: *t });
                        }
                        *h_next = (h * factor).max(min_step);
                    }
                }
                *t = t_end;
            }
        }
        Ok(())
    }

    fn sample(&mut self, y: &[f64], t: f64) -> Result<Sample> {
        let acc = self.sys.accelerations(t, y).map_err(|e| at_time(e, t))?;
        let constraint_error = self.sys.constraint_error(t, y);
        self.stats.max_constraint_error = self.stats.max_constraint_error.max(constraint_error);
        self.stats.redundant_equations = self.stats.redundant_equations.max(acc.row_count().saturating_sub(acc.rank));
        Ok(Sample {
            time: t,
            bodies: self.sys.body_states(y, &acc),
            joints: self.sys.joint_results(y, &acc),
            drives: self.sys.drive_efforts(&acc),
            energy: self.sys.energy(y),
            constraint_error,
        })
    }
}

/// Simulates `model` for `settings.duration`, returning the states at every output interval
/// (the first at t = 0, after the start has been projected onto the joints).
pub fn simulate(model: &Model, settings: &Settings) -> Result<Trajectory> {
    simulate_monitored(model, settings, &mut |_, _| true)
}

/// As [`simulate`], reporting time and remaining constraint error at the projected
/// start and each accepted step, including internal keys. Return false to cancel.
pub fn simulate_monitored(model: &Model, settings: &Settings, monitor: &mut dyn FnMut(f64, f64) -> bool) -> Result<Trajectory> {
    settings.validate()?;
    let sys = System::new(model, settings.baumgarte)?;
    let mut y = sys.initial_state(model)?;
    let mut run = Run {
        // At time zero the final key of a drive may already have been reached.
        drive_segment: 0.0..next_drive_key(model, 0.0),
        monitor,
        sys: &sys,
        settings,
        stats: Stats::default(),
        impacts: Vec::new(),
        episodes: (0..sys.stop_count()).map(|_| None).collect(),
        resting: Vec::new(),
    };
    run.resting = run.start_resting(&y);
    // An inconsistent start (frames a little apart, velocities the joints don't allow, drives
    // starting elsewhere) is brought onto the joints first, whether or not later steps project.
    let start = y.clone();
    let pending = run.project(&start, 0.0, &mut y, 0.0)?;
    sys.resync(&mut y);
    run.accept(pending, &y, 0.0)?;
    run.begin(&y);
    let count = (settings.duration / settings.output_interval).ceil() as usize;
    let mut samples = Vec::with_capacity(count + 1);
    samples.push(run.sample(&y, 0.0)?);
    let mut t = 0.0;
    let mut h_next = match settings.integrator {
        Integrator::Rk4 { step } => step,
        Integrator::Adaptive { min_step, max_step, .. } => (settings.output_interval * 0.1).clamp(min_step, max_step),
    };
    for k in 1..=count {
        // Division and multiplication can round in opposite directions, leaving
        // a spurious last interval or missing the exact final key.
        let nominal = k as f64 * settings.output_interval;
        let t_end = if k == count || settings.duration - nominal <= 4.0 * f64::EPSILON * settings.duration { settings.duration } else { nominal };
        if t_end <= t {
            continue;
        }
        // Do not straddle a key, even when it falls between output times.
        // Landing here is internal and must not add samples to the trajectory.
        while run.drive_segment.end <= t_end {
            let key = run.drive_segment.end;
            run.advance(model, &mut y, &mut t, key, &mut h_next)?;
            run.drive_segment = key..next_drive_key(model, key);
        }
        if t < t_end {
            run.advance(model, &mut y, &mut t, t_end, &mut h_next)?;
        }
        samples.push(run.sample(&y, t)?);
    }
    run.end(&mut y);
    run.impacts.sort_by(|a, b| a.time.total_cmp(&b.time));
    let stop_energy = (0..sys.stop_count()).map(|k| sys.stop_status(&y, k).map_or(0.0, |s| s.absorbed)).collect();
    Ok(Trajectory { samples, stats: run.stats, impacts: run.impacts, stop_energy })
}
