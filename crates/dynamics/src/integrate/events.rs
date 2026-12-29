//! Stepping with end-stop elements (compliant stops and dampers): a step that carries a joint
//! value past an element's position is cut back, by bisection, to the instant the value reaches
//! it, so that the element's force starts there; its contact is then under way until the value
//! is back on the free side. Each contact is recorded as an impact: when, how fast, the greatest
//! force, the deepest compression, the energy taken out. (The rigid stops are met by the velocity
//! projection of every step, see `integrate.rs`.)
//!
//! The step is also tried at half its length when an element is near, so that a value that goes
//! past it and comes back within one step is not missed. A step longer than the whole stay past
//! an element can still pass unseen when none is near at its start; keep the step short against
//! the quickest approach.

use super::{Pending, Run, at_time};
use crate::endstop::{Impact, ImpactOn, MAX_IMPACTS, StopLaw};
use crate::model::Integrator;
use crate::{DynamicsError, Result};
use solidcraft_math::det::DetMath;

/// Halvings of a step cut back to a crossing at most.
const MAX_BISECTIONS: usize = 100;
/// The interval (s) the crossing is found to.
const BISECT_TOL: f64 = 1e-13;

/// The contact of an end-stop element that is under way.
#[derive(Clone, Debug)]
pub(super) struct Episode {
    time: f64,
    arrival: f64,
    absorbed_at_start: f64,
    peak: f64,
    deepest: f64,
}

impl Run<'_> {
    /// One step of `h` from `y` at `t`, not yet normalised or projected, and its error norm (0
    /// for a fixed step).
    fn raw_step(&mut self, t: f64, y: &[f64], h: f64) -> Result<(Vec<f64>, f64)> {
        match self.settings.integrator {
            Integrator::Rk4 { .. } => Ok((self.rk4(t, y, h).map_err(|e| at_time(e, t))?, 0.0)),
            Integrator::Adaptive { rel_tol, abs_tol, .. } => self.dopri(t, y, h, rel_tol, abs_tol).map_err(|e| at_time(e, t)),
        }
    }

    /// A step of `h` from `y` at `t`, finished (normalised and projected onto the joints), with
    /// what it met on the rigid stops and its error norm.
    fn trial(&mut self, t: f64, y: &[f64], h: f64) -> Result<(Vec<f64>, Pending, f64)> {
        let (mut next, err) = self.raw_step(t, y, h)?;
        let pending = self.finish_step(y, t, &mut next, t + h)?;
        Ok((next, pending, err))
    }

    /// Advance `y` from `t` to `t_end` exactly, stopping at the instant each element is reached.
    pub(super) fn advance_stops(&mut self, y: &mut Vec<f64>, t: &mut f64, t_end: f64, h_next: &mut f64) -> Result<()> {
        let eps = 1e-12 * t_end.abs().max(1.0);
        while t_end - *t > eps {
            self.count_step(*t)?;
            let remaining = t_end - *t;
            let h = match self.settings.integrator {
                // Equal steps no longer than `step` that land on t_end.
                Integrator::Rk4 { step } => remaining / (remaining / step).ceil().max(1.0),
                Integrator::Adaptive { min_step, max_step, .. } => h_next.clamp(min_step, max_step).min(remaining),
            };
            let (mut state, err) = self.raw_step(*t, y, h)?;
            // The usual controller: 0.9·err^(−1/5), within [0.2, 5].
            let factor = if err > 0.0 { (0.9 * err.det_powf(-0.2)).clamp(0.2, 5.0) } else { 5.0 };
            // A step the error control rejects is shrunk, unless it carries a value past an element:
            // the force that starts there is what makes its error large, and no shorter step is
            // needed once the step is cut back to the instant the element is reached (below).
            let too_rough = err > 1.0;
            let landed = h >= remaining;
            let t_new = if landed { t_end } else { *t + h };
            let (mut pending, mut events) = if too_rough {
                (Pending::default(), self.sys.entering(y, &state))
            } else {
                let pending = self.finish_step(&y[..], *t, &mut state, t_new)?;
                (pending, self.sys.entering(y, &state))
            };
            if too_rough {
                if events.is_empty() {
                    self.reject_rough(*t, h, factor, h_next)?;
                    continue;
                }
                // The next step is shorter in either case, as for any step the error rejects.
                if let Integrator::Adaptive { min_step, .. } = self.settings.integrator {
                    *h_next = (h * factor).max(min_step);
                }
            }
            // `state` is the state at `hi`, past the elements in `events`.
            let mut hi = h;
            if events.is_empty() && self.sys.armed_near(y, h) {
                let half = 0.5 * h;
                let (mid, mid_pending, _) = self.trial(*t, y, half)?;
                let early = self.sys.entering(y, &mid);
                if !early.is_empty() {
                    events = early;
                    hi = half;
                    state = mid;
                    pending = mid_pending;
                }
            }
            if events.is_empty() {
                *t = t_new;
                *y = state;
                self.stats.steps += 1;
                if matches!(self.settings.integrator, Integrator::Adaptive { .. }) && (!landed || factor < 1.0) {
                    *h_next = h * factor;
                }
                self.accept(pending, y, *t)?;
                self.track(y, &[]);
                continue;
            }
            // Cut the step back to the last instant no element in `events` is past its position.
            let t0 = *t;
            // `err_lo` is the error of the probe kept at `lo` (none was taken at 0).
            let (mut lo, mut y_lo, mut lo_pending, mut err_lo) = (0.0, y.clone(), Pending::default(), 0.0);
            for _ in 0..MAX_BISECTIONS {
                if hi - lo <= BISECT_TOL {
                    break;
                }
                let mid_h = 0.5 * (lo + hi);
                // A probe is a step taken and cut back: it counts against the step budget.
                self.count_step(t0)?;
                self.stats.rejected += 1;
                let (probe, probe_pending, probe_err) = self.trial(t0, y, mid_h)?;
                if self.sys.crossed(&probe, &events) {
                    hi = mid_h;
                    state = probe;
                } else {
                    lo = mid_h;
                    y_lo = probe;
                    lo_pending = probe_pending;
                    err_lo = probe_err;
                }
            }
            // A rough step is accepted only as far as the element: it is rejected when no probe
            // found it past an element (no crossing), or when the part kept up to the element is
            // still out of tolerance (the error came from something other than the force that
            // starts there, or the rough solution crosses where the accurate one does not).
            if too_rough && (hi >= h || err_lo > 1.0) {
                self.reject_rough(t0, h, factor, h_next)?;
                continue;
            }
            let mut hitting = self.sys.crossed_set(&state, &events);
            if hitting.is_empty() {
                hitting = events;
            }
            *t = (t0 + lo).min(t_end);
            *y = y_lo;
            self.stats.steps += 1;
            self.accept(lo_pending, y, *t)?;
            for &k in &hitting {
                self.engage(*t, y, k);
            }
            // Cut back to a hair before the position, a fast value may still be on its free
            // side: the contacts just begun end no sooner than the next step.
            self.track(y, &hitting);
        }
        *t = t_end;
        Ok(())
    }

    /// Rejects the step of `h` at `t` whose error is above the tolerance, and shrinks the next
    /// one; fails when `h` is already the shortest step.
    fn reject_rough(&mut self, t: f64, h: f64, factor: f64, h_next: &mut f64) -> Result<()> {
        self.stats.rejected += 1;
        if let Integrator::Adaptive { min_step, .. } = self.settings.integrator {
            if h <= min_step * (1.0 + 1e-9) {
                return Err(DynamicsError::StepTooSmall { time: t });
            }
            *h_next = (h * factor).max(min_step);
        }
        Ok(())
    }

    /// Element `k` starts its contact at `t`: it is not looked for again until it ends.
    fn engage(&mut self, t: f64, y: &mut [f64], k: usize) {
        let Some(status) = self.sys.stop_status(y, k) else { return };
        self.sys.set_flag(y, k, true);
        if let Some(slot) = self.episodes.get_mut(k) {
            *slot = Some(Episode {
                time: t,
                arrival: status.rate.max(0.0),
                absorbed_at_start: status.absorbed,
                peak: status.force,
                deepest: status.gap.max(0.0),
            });
        }
    }

    /// Follows the contacts under way after a step: the greatest force and the deepest
    /// compression so far, and the end of a contact (the value back on the free side), but for
    /// the elements in `fresh`, whose contact begins at this state.
    fn track(&mut self, y: &mut [f64], fresh: &[usize]) {
        for k in 0..self.sys.stop_count() {
            let Some(status) = self.sys.stop_status(y, k) else { continue };
            let mut over = false;
            if let Some(Some(episode)) = self.episodes.get_mut(k) {
                episode.peak = episode.peak.max(status.force);
                episode.deepest = episode.deepest.max(status.gap);
                over = status.gap <= 0.0 && !fresh.contains(&k);
            }
            if over {
                self.close(k, y);
            }
        }
    }

    /// Ends the contact of element `k`: its impact is recorded.
    fn close(&mut self, k: usize, y: &mut [f64]) {
        let Some(episode) = self.episodes.get_mut(k).and_then(Option::take) else { return };
        let Some(status) = self.sys.stop_status(y, k) else { return };
        self.sys.set_flag(y, k, false);
        let stroke = match self.sys.stop_law(k) {
            Some(StopLaw::Damper { stroke, .. }) => Some(*stroke),
            _ => None,
        };
        if self.impacts.len() < MAX_IMPACTS {
            self.impacts.push(Impact {
                time: episode.time,
                on: ImpactOn::EndStop(k),
                bound: self.sys.stop_bound(k),
                arrival_speed: episode.arrival,
                peak_force: Some(episode.peak),
                impulse: None,
                absorbed_energy: (status.absorbed - episode.absorbed_at_start).max(0.0),
                stroke_used: Some(stroke.map_or(episode.deepest, |s| episode.deepest.min(s))),
                bottomed_out: stroke.is_some_and(|s| episode.deepest >= s * (1.0 - 1e-9)),
            });
        }
    }

    /// The contacts already under way at the start (a value that begins past an element).
    pub(super) fn begin(&mut self, y: &[f64]) {
        for k in 0..self.sys.stop_count() {
            let Some(status) = self.sys.stop_status(y, k) else { continue };
            if status.engaged
                && let Some(slot) = self.episodes.get_mut(k)
            {
                *slot =
                    Some(Episode { time: 0.0, arrival: 0.0, absorbed_at_start: status.absorbed, peak: status.force, deepest: status.gap.max(0.0) });
            }
        }
    }

    /// The contacts still going on at the end of the run are reported as they stand.
    pub(super) fn end(&mut self, y: &mut [f64]) {
        for k in 0..self.sys.stop_count() {
            self.close(k, y);
        }
    }
}
