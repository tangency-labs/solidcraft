//! End-stop elements on joint values (compliant stops and end-of-stroke dampers): their forces
//! and the tests the integrator's event handling asks (`integrate/events.rs`); and what the
//! integrator needs to see the impacts on the rigid stops (`Model::stops`), which the velocity
//! projection meets. The model is described in `endstop.rs`.
//!
//! Each end-stop element has two numbers in the flat state, after the work: a flag, and the
//! energy it has taken out (µJ). The flag says its contact is under way, so that the step that
//! carries the value past its position is cut back once, not looked for again.

use std::f64::consts::TAU;

use solidcraft_geom::Vec3Geom;

use super::{CoordKind, Kin, RANK_TOL, STRIDE, System, v3};
use crate::endstop::{Bound, StopLaw};
use crate::linalg::{PsdFactor, Sym, solve_psd};

/// Numbers per end-stop element in the flat state: the flag and the energy taken out.
pub(super) const STOP_STRIDE: usize = 2;

/// A value this far (rad or mm) past an element's position is still taken as on its free side.
const CONTACT_TOL: f64 = 1e-9;

/// How far (rad or mm) before its position an element whose contact is under way still acts on
/// the rate alone: the step cut back to an arrival leaves the value up to a hair short of it.
const ONSET_BAND: f64 = 1e-6;

/// One end-stop element, ready to integrate.
pub(super) struct StopConst {
    /// The value it acts on, among the system's tracked values.
    pub(super) coord: usize,
    /// +1 for an upper stop, −1 for a lower one.
    pub(super) sign: f64,
    /// Where it starts, in the solver's numbering of the value (rad or mm).
    pub(super) start: f64,
    /// The joint's value at the start in the numbering `start` was given in (angles only).
    pub(super) reference: Option<f64>,
    pub(super) law: StopLaw,
}

impl StopConst {
    pub(super) fn new(coord: usize, bound: Bound, position: f64, reference: Option<f64>, law: StopLaw) -> StopConst {
        StopConst { coord, sign: bound.sign(), start: position, reference, law }
    }
}

/// What an end-stop element puts on its value at a state.
pub(super) struct StopLoad {
    pub(super) stop: usize,
    pub(super) coord: usize,
    /// The generalized force along the value (mN, or mN·mm).
    pub(super) force: f64,
    /// The power it dissipates (µW, kg·mm²/s³).
    pub(super) power: f64,
}

/// What an element does at excess `g` and excess rate `rate`.
struct Element {
    /// How hard it pushes the value back (≥ 0).
    inward: f64,
    /// The power it dissipates.
    power: f64,
    /// The energy it stores.
    stored: f64,
}

/// What an element of law `law` does at excess `g` and excess rate `rate`.
///
/// The element touches the value as the events see it, so that the force a damper (or a damped
/// stop) has from the very first instant, `c·ġ`, is neither felt before the contact is found nor
/// missed after: not in contact (`engaged` false), it acts only past `CONTACT_TOL`, so the last
/// stage of a step that lands on the position does not brake the value it then reports as
/// arriving; in contact, it acts from the position on, and within `ONSET_BAND` before it on the
/// rate alone (no spring, no preload, nothing stored), so the first stage of the step after the
/// cut-back, a hair short of the position, already has it.
fn element(law: &StopLaw, g: f64, rate: f64, engaged: bool) -> Option<Element> {
    if !(g > CONTACT_TOL || (engaged && g > -ONSET_BAND)) {
        return None;
    }
    if !(g > 0.0) {
        let resist = match law {
            StopLaw::Compliant { damping, .. } => (damping * rate).max(0.0),
            StopLaw::Damper { force, .. } => force.force(0.0, rate),
        };
        return Some(Element { inward: resist, power: resist * rate, stored: 0.0 });
    }
    match law {
        StopLaw::Compliant { stiffness, damping } => {
            let spring = stiffness * g;
            let inward = (spring + damping * rate).max(0.0);
            // What goes in is stored in the spring or dissipated; the one-sided clamp leaves the
            // spring's own release to the dissipation, so the books balance.
            Some(Element { inward, power: (inward - spring) * rate, stored: 0.5 * stiffness * g * g })
        }
        StopLaw::Damper { stroke, force, return_stiffness, return_preload } => {
            // Past its stroke the damper is bottomed out: it damps no more, its spring holds at
            // its full-stroke force, and the stop behind it takes the rest.
            let x = g.min(*stroke);
            let resist = if g < *stroke { force.force(g, rate) } else { 0.0 };
            let spring = return_stiffness * x + return_preload;
            let stored = 0.5 * return_stiffness * x * x + return_preload * x + spring * (g - x);
            Some(Element { inward: resist + spring, power: resist * rate, stored })
        }
    }
}

/// What the integrator needs to know about one end-stop element.
pub(crate) struct StopStatus {
    /// How far the value is past its position (rad or mm).
    pub(crate) gap: f64,
    /// Its rate (rad/s or mm/s), positive going further past.
    pub(crate) rate: f64,
    /// How hard it pushes back now.
    pub(crate) force: f64,
    /// Whether the flag is set (see the module's docs).
    pub(crate) engaged: bool,
    /// The energy the element has taken out so far (µJ).
    pub(crate) absorbed: f64,
}

/// What the velocity projection did at a rigid stop it met: the value was past a limit, or on it
/// and moving further out (the test `System::project_velocities` makes). See [`stop_pushes`].
pub(crate) struct StopPush {
    /// Its place in the model's stops.
    pub(crate) stop: usize,
    pub(crate) bound: Bound,
    /// The rate toward the stop the other equations leave, which the stop takes out (rad/s or
    /// mm/s, 0 or more).
    pub(crate) rate: f64,
    /// The inertia (kg·mm² or kg) its share of the energy the stops took gives at `rate`:
    /// `2·e/rate²` (0 when `rate` is 0).
    pub(crate) share_inertia: f64,
    /// The inertia (kg·mm² or kg) the value has along the stop's equation with the other
    /// equations (joints, drives, links, not the other stops) holding: `1 / S_K|C` for this stop
    /// alone. `None` when they already fix that direction: the stop then meets nothing.
    pub(crate) own_inertia: Option<f64>,
}

/// What each stop row takes in a velocity projection of matrix `s` (`J M⁻¹ Jᵀ`) and right-hand
/// side `ju` (`J u − ḟ`); `stops` are the stop rows as (row, stop, bound).
///
/// The projection onto every row is the projection onto the other rows `C` (joints, drives,
/// links) followed by the projection onto the stop rows `K` within what `C` allows (nested
/// subspaces, so the two give the one). The second part is the stops': they meet the matrix
/// `S_K|C = S_KK − S_KC S_CC⁺ S_CK` at the rates `r = ju_K − S_KC S_CC⁺ ju_C` that `C` leaves,
/// and take the kinetic energy `E = ½ μ·r` with `S_K|C μ = r`. `E` is exact and the same for
/// every solution `μ`, also when stops repeat each other (two geared values reaching limits
/// that match the gear ratio, with the gear held): only how `μ` is shared among them depends
/// on the solve. `C` is whatever `rows` holds at the state: a link that gives way at its
/// follower's stop (#9719) is not in it, and that stop then meets its own value alone.
///
/// So `E` is shared out by a rule that does not depend on the solve: in proportion to what
/// each stop would take alone, `r_k² / S_K|C,kk`. When the stops are not coupled (`S_K|C`
/// diagonal) that is exactly what each takes; when they are, it is a split whose sum is
/// exactly `E`. A stop row that `C` already fixes (a driven value held at the limit its drive
/// is clamped to) has no direction left: the drive holds it, and it takes nothing.
///
/// A row is taken as fixed by `C` by the solve's own rank test (`RANK_TOL`), measured against
/// its own diagonal `S_kk` rather than the largest one of the system, so that a light value
/// beside heavy ones is not taken for fixed.
pub(super) fn stop_pushes(s: &Sym, ju: &[f64], stops: &[(usize, usize, Bound)]) -> Vec<StopPush> {
    if stops.is_empty() {
        return Vec::new();
    }
    let others: Vec<usize> = (0..ju.len()).filter(|r| !stops.iter().any(|&(row, _, _)| row == *r)).collect();
    let mut scc = Sym::zeros(others.len());
    for (i, &a) in others.iter().enumerate() {
        for (j, &b) in others.iter().enumerate() {
            scc.set(i, j, s.get(a, b));
        }
    }
    // `S_CC⁺ v` over the other rows, from one factorisation. The right-hand sides are consistent
    // (`S_CK` and `ju_C` lie in the range of `S_CC`), so the pivoted solve is exact.
    let factor = if others.is_empty() { None } else { PsdFactor::new(scc, RANK_TOL) };
    let solve_c = |v: Vec<f64>| -> Vec<f64> {
        let n = v.len();
        factor.as_ref().and_then(|f| f.solve(&v)).unwrap_or_else(|| vec![0.0; n])
    };
    // `S_kC · x` for stop row `k`.
    let across = |k: usize, x: &[f64]| -> f64 { others.iter().zip(x).map(|(&c, v)| s.get(k, c) * v).sum() };
    let left = solve_c(others.iter().map(|&c| ju.get(c).copied().unwrap_or(0.0)).collect());
    let reach: Vec<Vec<f64>> = stops.iter().map(|&(k, _, _)| solve_c(others.iter().map(|&c| s.get(c, k)).collect())).collect();
    let m = stops.len();
    let mut reduced = Sym::zeros(m);
    for (i, &(ki, _, _)) in stops.iter().enumerate() {
        for (j, (&(kj, _, _), x)) in stops.iter().zip(&reach).enumerate() {
            reduced.set(i, j, s.get(ki, kj) - across(ki, x));
        }
    }
    let rates: Vec<f64> = stops.iter().map(|&(k, _, _)| ju.get(k).copied().unwrap_or(0.0) - across(k, &left)).collect();
    let free: Vec<bool> = stops.iter().enumerate().map(|(i, &(k, _, _))| reduced.get(i, i) > RANK_TOL * s.get(k, k)).collect();
    // `E` from the stops with a direction of their own, the others left out of the solve.
    let mut kept = Sym::zeros(m);
    for i in (0..m).filter(|&i| free.get(i) == Some(&true)) {
        for j in (0..m).filter(|&j| free.get(j) == Some(&true)) {
            kept.set(i, j, reduced.get(i, j));
        }
    }
    let rhs: Vec<f64> = rates.iter().zip(&free).map(|(r, f)| if *f { *r } else { 0.0 }).collect();
    let mu = solve_psd(kept, &rhs, RANK_TOL).map_or_else(|| vec![0.0; m], |(x, _)| x);
    let energy = (0.5 * mu.iter().zip(&rhs).map(|(u, r)| u * r).sum::<f64>()).max(0.0);
    // What each would take alone, and their sum.
    let alone: Vec<f64> = (0..m)
        .map(|i| {
            let (r, own) = (rhs.get(i).copied().unwrap_or(0.0), reduced.get(i, i));
            if free.get(i) == Some(&true) && own > 0.0 { r * r / own } else { 0.0 }
        })
        .collect();
    let total: f64 = alone.iter().sum();
    stops
        .iter()
        .enumerate()
        .map(|(i, &(_, stop, bound))| {
            let sign = if bound == Bound::Max { 1.0 } else { -1.0 };
            let free = free.get(i) == Some(&true);
            let own = reduced.get(i, i);
            let rate = if free { (sign * rates.get(i).copied().unwrap_or(0.0)).max(0.0) } else { 0.0 };
            let share = if total > 0.0 { energy * alone.get(i).copied().unwrap_or(0.0) / total } else { 0.0 };
            StopPush {
                stop,
                bound,
                rate,
                share_inertia: if rate > 0.0 { 2.0 * share / (rate * rate) } else { 0.0 },
                own_inertia: (free && own > 0.0).then(|| 1.0 / own),
            }
        })
        .collect()
}

impl System {
    /// The end-stop elements.
    pub(crate) fn stop_count(&self) -> usize {
        self.end_stops.len()
    }

    pub(crate) fn stop_law(&self, k: usize) -> Option<&StopLaw> {
        self.end_stops.get(k).map(|s| &s.law)
    }

    /// Where element `k`'s numbers start in the flat state.
    pub(super) fn stop_slot(&self, k: usize) -> usize {
        self.work_base() + 2 + STOP_STRIDE * k
    }

    fn flag(&self, y: &[f64], k: usize) -> bool {
        y.get(self.stop_slot(k)).is_some_and(|v| *v > 0.5)
    }

    pub(crate) fn set_flag(&self, y: &mut [f64], k: usize, on: bool) {
        if let Some(slot) = y.get_mut(self.stop_slot(k)) {
            *slot = if on { 1.0 } else { 0.0 };
        }
    }

    /// The excess of element `k` (how far its value is past its position) and its rate.
    fn gap(&self, kin: &[Kin], y: &[f64], k: usize) -> (f64, f64) {
        let Some(s) = self.end_stops.get(k) else { return (f64::NEG_INFINITY, 0.0) };
        let row = self.coord_row(kin, y, s.coord);
        (s.sign * (row.phi - s.start), s.sign * row.rate(kin))
    }

    /// The elements' forces at a state.
    pub(super) fn stop_loads(&self, kin: &[Kin], y: &[f64]) -> Vec<StopLoad> {
        let mut out = Vec::new();
        for (k, s) in self.end_stops.iter().enumerate() {
            let (g, rate) = self.gap(kin, y, k);
            if let Some(e) = element(&s.law, g, rate, self.flag(y, k)) {
                out.push(StopLoad { stop: k, coord: s.coord, force: -s.sign * e.inward, power: e.power });
            }
        }
        out
    }

    /// The energy their springs store (µJ).
    pub(super) fn stop_energy(&self, kin: &[Kin], y: &[f64]) -> f64 {
        let mut total = 0.0;
        for (k, s) in self.end_stops.iter().enumerate() {
            let (g, rate) = self.gap(kin, y, k);
            if let Some(e) = element(&s.law, g, rate, self.flag(y, k)) {
                total += e.stored;
            }
        }
        total
    }

    /// Moves each angular element by the whole turns between the numbering it was given in and
    /// the one the solver counts from the start.
    pub(super) fn align_stops(&mut self, y: &[f64]) {
        if self.end_stops.is_empty() {
            return;
        }
        let kin = self.kinematics(y);
        let shifts: Vec<f64> = self
            .end_stops
            .iter()
            .map(|s| {
                let angle = self.coords.get(s.coord).is_some_and(|c| c.kind == CoordKind::Angle);
                match (angle, s.reference) {
                    (true, Some(reference)) => {
                        let now = self.coord_row(&kin, y, s.coord).phi;
                        let turns = ((reference - now) / TAU).round();
                        if turns.is_finite() { turns * TAU } else { 0.0 }
                    }
                    _ => 0.0,
                }
            })
            .collect();
        for (s, shift) in self.end_stops.iter_mut().zip(shifts) {
            s.start -= shift;
        }
    }

    /// An element the value is already past at the start is under way.
    pub(super) fn start_contacts(&self, y: &mut [f64]) {
        if self.end_stops.is_empty() {
            return;
        }
        let kin = self.kinematics(y);
        let view: &[f64] = y;
        let on: Vec<bool> = (0..self.end_stops.len()).map(|k| self.gap(&kin, view, k).0 > CONTACT_TOL).collect();
        for (k, on) in on.into_iter().enumerate() {
            if on {
                self.set_flag(y, k, true);
            }
        }
    }

    /// What element `k` is doing at `y`.
    pub(crate) fn stop_status(&self, y: &[f64], k: usize) -> Option<StopStatus> {
        let s = self.end_stops.get(k)?;
        let kin = self.kinematics(y);
        let (gap, rate) = self.gap(&kin, y, k);
        let force = element(&s.law, gap, rate, self.flag(y, k)).map_or(0.0, |e| e.inward);
        Some(StopStatus { gap, rate, force, engaged: self.flag(y, k), absorbed: y.get(self.stop_slot(k) + 1).copied().unwrap_or(0.0) })
    }

    /// The elements a step from `before` to `after` carries past their position: on the free
    /// side (or at the position) before, not in contact, and past it after.
    pub(crate) fn entering(&self, before: &[f64], after: &[f64]) -> Vec<usize> {
        if self.end_stops.is_empty() {
            return Vec::new();
        }
        let (kb, ka) = (self.kinematics(before), self.kinematics(after));
        (0..self.end_stops.len())
            .filter(|&k| !self.flag(before, k) && self.gap(&kb, before, k).0 <= CONTACT_TOL && self.gap(&ka, after, k).0 > CONTACT_TOL)
            .collect()
    }

    /// Whether any of `stops` is past its position at `y`.
    pub(crate) fn crossed(&self, y: &[f64], stops: &[usize]) -> bool {
        let kin = self.kinematics(y);
        stops.iter().any(|&k| self.gap(&kin, y, k).0 > CONTACT_TOL)
    }

    /// Those of `stops` that are past their position at `y`.
    pub(crate) fn crossed_set(&self, y: &[f64], stops: &[usize]) -> Vec<usize> {
        let kin = self.kinematics(y);
        stops.iter().copied().filter(|&k| self.gap(&kin, y, k).0 > CONTACT_TOL).collect()
    }

    /// Whether an element not in contact is close enough that a step of `h` could pass it and
    /// come back (a step's two ends alone would miss that).
    pub(crate) fn armed_near(&self, y: &[f64], h: f64) -> bool {
        if self.end_stops.is_empty() {
            return false;
        }
        let kin = self.kinematics(y);
        (0..self.end_stops.len()).any(|k| {
            let (g, rate) = self.gap(&kin, y, k);
            !self.flag(y, k) && g <= CONTACT_TOL && -g <= 2.0 * rate.abs() * h + 1e-3
        })
    }

    /// Which end of its value element `k` guards.
    pub(crate) fn stop_bound(&self, k: usize) -> Bound {
        if self.end_stops.get(k).is_some_and(|s| s.sign < 0.0) { Bound::Min } else { Bound::Max }
    }

    // ---- Rigid stops ----

    /// Each rigid stop's two ends (lower, then upper): how far the value is past the limit
    /// (`sign·(value − limit)`, negative inside) and its rate toward it.
    pub(crate) fn rigid_sides(&self, y: &[f64]) -> Vec<[(f64, f64); 2]> {
        if self.stops.is_empty() {
            return Vec::new();
        }
        let kin = self.kinematics(y);
        self.stops
            .iter()
            .map(|&(i, lo, hi)| {
                let r = self.coord_row(&kin, y, i);
                let rate = r.rate(&kin);
                [(lo - r.phi, -rate), (r.phi - hi, rate)]
            })
            .collect()
    }

    /// How far the value of rigid stop `k` is past its `bound`'s limit, its rate and its
    /// acceleration toward it, with `ydot` the derivative found at `y`.
    pub(crate) fn rigid_motion(&self, y: &[f64], ydot: &[f64], k: usize, bound: Bound) -> Option<(f64, f64, f64)> {
        let &(i, lo, hi) = self.stops.get(k)?;
        let kin = self.kinematics(y);
        let r = self.coord_row(&kin, y, i);
        // The value's second derivative: J u̇ + J̇ u.
        let accel: f64 = r
            .blocks()
            .map(|(b, l, a)| {
                let at = b * STRIDE;
                l.dot(v3(ydot, at + 7)) + a.dot(v3(ydot, at + 10))
            })
            .sum::<f64>()
            + r.jdot_u;
        let (limit, sign) = match bound {
            Bound::Max => (hi, 1.0),
            Bound::Min => (lo, -1.0),
        };
        Some((sign * (r.phi - limit), sign * r.rate(&kin), sign * accel))
    }

    /// Adds `energy` (µJ) to the energy dissipated in `y`.
    pub(crate) fn book_dissipated(&self, y: &mut [f64], energy: f64) {
        if let Some(slot) = y.get_mut(self.work_base() + 1) {
            *slot += energy;
        }
    }
}
