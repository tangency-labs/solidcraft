//! Non-circular gears: a centre-pivoted elliptical gear and its conjugate.
//!
//! Gear 1's pitch curve is an ellipse turning about its centre. Its mate, also turning about its
//! own centre at distance A, must roll on it without slipping: r₁ + r₂ = A and dφ₂/dφ₁ = r₁/r₂.
//! A is found so that the mate closes after one turn (both have the same teeth), and the mate's
//! pitch curve comes out of the integral (it is very nearly an ellipse too).
//!
//! The teeth are generated as a hob would cut them: the basic rack rolls along each pitch curve
//! (its pitch line tangent to the curve, its length matching the arc length), and the gear keeps
//! what no position of the rack's teeth reaches, up to the tip curve (the pitch curve moved out
//! by the addendum). The result is sampled along rays from the pivot, so each tooth's outline is
//! a fine polyline; undercut flanks that fold back past a ray are approximated.

use crate::det;
use std::f64::consts::{PI, TAU};

use crate::geom::{Outline, Seg, V2};

/// An elliptical gear pair: its teeth, module, ellipse and tooth form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EllipticPair {
    /// Each gear's tooth count.
    pub teeth: u32,
    /// The module (mm).
    pub module: f64,
    /// The ellipse's eccentricity (0 a circle).
    pub eccentricity: f64,
    /// Pressure angle (radians).
    pub pressure_angle: f64,
    /// Addendum coefficient.
    pub addendum: f64,
    /// Dedendum coefficient.
    pub dedendum: f64,
    /// Circular backlash at the pitch curve, taken off each gear's teeth.
    pub backlash: f64,
}

/// The pair's pitch curves and numbers.
#[derive(Clone, Debug)]
pub struct Pitch {
    /// Gear 1's pitch radius at its body angle θ, sampled at θ = 2πi/n.
    pub r1: Vec<f64>,
    /// Gear 2's pitch curve in its body frame (counter-clockwise from its contact point at t = 0).
    pub curve2: Vec<V2>,
    /// Centre distance.
    pub center: f64,
    /// Gear 1's ellipse's semi-major axis.
    pub a: f64,
    /// Gear 1's ellipse's semi-minor axis.
    pub b: f64,
    /// Smallest instantaneous ratio ω₂/ω₁.
    pub ratio_min: f64,
    /// Largest instantaneous ratio ω₂/ω₁.
    pub ratio_max: f64,
}

const N: usize = 3600;

/// The index after `i` round a closed loop of `n` points.
fn next(i: usize, n: usize) -> usize {
    if i + 1 < n { i + 1 } else { 0 }
}

/// Each point of a closed loop with the one after it (the last with the first).
fn edges_of<T>(pts: &[T]) -> impl Iterator<Item = (&T, &T)> {
    pts.iter().zip(pts.iter().cycle().skip(1))
}

impl EllipticPair {
    fn ellipse(&self, b: f64, th: f64) -> f64 {
        let e = self.eccentricity;
        b / (1.0 - e * e * det::powi(det::cos(th), 2)).max(1e-12).sqrt()
    }
    /// The pitch curves.
    pub fn pitch(&self) -> Pitch {
        let e = self.eccentricity.clamp(0.0, 0.95);
        // Scale so the perimeter holds the teeth at this module.
        let perim = |b: f64| -> f64 {
            let pts: Vec<V2> = (0..=N).map(|i| V2::polar(self.ellipse(b, TAU * i as f64 / N as f64), TAU * i as f64 / N as f64)).collect();
            pts.iter().zip(pts.iter().skip(1)).map(|(p, q)| p.dist(*q)).sum()
        };
        let want = PI * self.module * f64::from(self.teeth);
        let b = want / perim(1.0);
        let a = b / (1.0 - e * e).sqrt();
        let r1: Vec<f64> = (0..N).map(|i| self.ellipse(b, TAU * i as f64 / N as f64)).collect();
        // The mate's turn for one turn of gear 1 at centre distance `c` (trapezoid rule).
        let turn = |c: f64| -> f64 {
            let dt = TAU / N as f64;
            r1.iter().map(|r| r / (c - r)).sum::<f64>() * dt
        };
        let rmax = r1.iter().copied().fold(0.0, f64::max);
        let (mut lo, mut hi) = (rmax * 1.000001, rmax * 4.0);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if turn(mid) > TAU {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let c = 0.5 * (lo + hi);
        // Gear 2: contact at body angle π at t = 0; gear 1's contact point is at θ = −t.
        let dt = TAU / N as f64;
        let mut psi = PI;
        let mut curve2 = Vec::new();
        let (mut rmin_ratio, mut rmax_ratio) = (f64::MAX, 0.0f64);
        let r_at = |k: usize| r1.get(k % N).copied().unwrap_or(0.0);
        for i in 0..N {
            let r = r_at(N - i);
            curve2.push(V2::polar(c - r, psi));
            let k = r / (c - r);
            rmin_ratio = rmin_ratio.min(k);
            rmax_ratio = rmax_ratio.max(k);
            let rn = r_at(N - i - 1);
            psi += 0.5 * (k + rn / (c - rn)) * dt;
        }
        Pitch { r1, curve2, center: c, a, b, ratio_min: rmin_ratio, ratio_max: rmax_ratio }
    }
    /// Gear 1's pitch curve, counter-clockwise from θ = 0.
    pub fn curve1(p: &Pitch) -> Vec<V2> {
        p.r1.iter().enumerate().map(|(i, r)| V2::polar(*r, TAU * i as f64 / p.r1.len() as f64)).collect()
    }
    /// The teeth cut round a closed counter-clockwise pitch curve, the tooth spaces centred at arc
    /// lengths `first_space` + k·pitch from the curve's first point.
    pub fn teeth(&self, curve: &[V2], first_space: f64) -> Outline {
        let n = curve.len();
        if n < 3 {
            return Outline { segs: Vec::new() };
        }
        // Arc length at each point (and round to the first again).
        let mut s = vec![0.0];
        for (a, b) in edges_of(curve) {
            let last = s.last().copied().unwrap_or(0.0);
            s.push(last + a.dist(*b));
        }
        let total = s.last().copied().unwrap_or(0.0);
        let z = f64::from(self.teeth.max(3));
        let p = total / z;
        let m = self.module;
        let (ha, hf) = (self.addendum * m, self.dedendum * m);
        let tan = det::tan(self.pressure_angle);
        // Rays from the pivot, and positions of the cutter, per tooth (fewer for many teeth, whose
        // flanks are nearly straight).
        let (rays_per_tooth, steps_per_tooth) = if self.teeth <= 80 { (48, 32) } else { (32, 16) };
        // Capped: a hostile tooth count times the rays per tooth overflows a 32-bit usize (wasm)
        // and would ask for gigabytes; past the cap the teeth are drawn with fewer rays.
        let zt = usize::try_from(self.teeth.max(3)).unwrap_or(usize::MAX);
        let rays = zt.saturating_mul(rays_per_tooth).min(MOST_RAYS);
        let ray_angle = |k: usize| TAU * k as f64 / rays as f64;
        // The tip curve: the pitch radius along each ray plus the addendum.
        // The curve point whose polar angle is nearest (the curves are star-shaped).
        let mut by_angle: Vec<(f64, f64)> = curve.iter().map(|q| (q.angle().rem_euclid(TAU), q.len())).collect();
        by_angle.sort_by(|a, b| a.0.total_cmp(&b.0));
        let pitch_r = |ang: f64| -> f64 {
            let a = ang.rem_euclid(TAU);
            let i = by_angle.partition_point(|q| q.0 < a);
            // The points either side of the angle, round the turn.
            let lo = if i == 0 { by_angle.last() } else { by_angle.get(i - 1) };
            let hi = by_angle.get(i).or_else(|| by_angle.first());
            let (Some(&lo), Some(&hi)) = (lo, hi) else {
                return 0.0;
            };
            let off = |q: (f64, f64)| {
                let d = (q.0 - a).rem_euclid(TAU);
                d.min(TAU - d)
            };
            if off(lo) < off(hi) { lo.1 } else { hi.1 }
        };
        let mut out: Vec<f64> = (0..rays).map(|k| pitch_r(ray_angle(k)) + ha).collect();
        // Points and frames along the curve.
        let at = |sv: f64| -> (V2, V2) {
            let sv = sv.rem_euclid(total);
            let i = match s.binary_search_by(|x| x.total_cmp(&sv)) {
                Ok(i) => i.min(n.saturating_sub(1)),
                Err(i) => i.saturating_sub(1).min(n.saturating_sub(1)),
            };
            let (Some(&q0), Some(&q1), Some(&s0), Some(&s1)) = (curve.get(i), curve.get(next(i, n)), s.get(i), s.get(i + 1)) else {
                return (V2::ZERO, V2::new(1.0, 0.0));
            };
            let seg = (s1 - s0).max(1e-12);
            let t = (q1 - q0).norm();
            (q0.lerp(q1, (sv - s0) / seg), t)
        };
        let total_steps = zt.saturating_mul(steps_per_tooth).min(MOST_RAYS);
        let backlash = self.backlash / 2.0;
        for j in 0..total_steps {
            let sc = total * j as f64 / total_steps as f64;
            let (c, t) = at(sc);
            let nrm = V2::new(-t.y, t.x); // inwards (left of a counter-clockwise curve)
            // Cutter teeth near the contact point.
            let k0 = ((sc - first_space) / p).round();
            for dk in -1..=1 {
                let sk = first_space + (k0 + f64::from(dk)) * p;
                let x0 = sk - sc;
                let half = |y: f64| p / 4.0 + backlash - y * tan;
                let ys = [-ha - 0.5 * m, hf];
                let quad = [
                    c + t * (x0 - half(ys[0])) + nrm * ys[0],
                    c + t * (x0 - half(ys[1])) + nrm * ys[1],
                    c + t * (x0 + half(ys[1])) + nrm * ys[1],
                    c + t * (x0 + half(ys[0])) + nrm * ys[0],
                ];
                // The rays the quad spans.
                let angs: Vec<f64> = quad.iter().map(|q| q.angle()).collect();
                let base = angs.first().copied().unwrap_or(0.0);
                let rel: Vec<f64> = angs.iter().map(|a| (a - base + PI).rem_euclid(TAU) - PI).collect();
                let (lo, hi) = rel.iter().fold((f64::MAX, f64::MIN), |(l, h), r| (l.min(*r), h.max(*r)));
                let k_lo = ((base + lo) / TAU * rays as f64).ceil() as i64;
                let k_hi = ((base + hi) / TAU * rays as f64).floor() as i64;
                for kr in k_lo..=k_hi {
                    let Some(k) = kr.checked_rem_euclid(rays as i64) else {
                        continue;
                    };
                    let k = k as usize;
                    let d = V2::polar(1.0, ray_angle(k));
                    // Nearest crossing of the ray with the quad's edges.
                    for (&a, &b) in edges_of(&quad) {
                        let ab = b - a;
                        let den = d.cross(ab);
                        if den.abs() < 1e-15 {
                            continue;
                        }
                        let rho = a.cross(ab) / den;
                        let u = a.cross(d) / den;
                        if let Some(o) = out.get_mut(k).filter(|o| (0.0..=1.0).contains(&u) && rho > 0.0 && rho < **o) {
                            *o = rho;
                        }
                    }
                }
            }
        }
        let pts: Vec<V2> = out.iter().enumerate().map(|(k, r)| V2::polar(*r, ray_angle(k))).collect();
        let kept = simplify_closed(&pts, 0.002 * m);
        let segs = edges_of(&kept).map(|(a, b)| Seg::Line(*a, *b)).collect();
        Outline { segs }
    }
}

/// The most rays (and cutter positions) [`EllipticPair::teeth`] takes round a gear.
pub const MOST_RAYS: usize = 1 << 20;

/// Drops points that lie within `tol` of the line through their neighbours (closed polyline).
fn simplify_closed(p: &[V2], tol: f64) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for (i, (&cur, &next)) in edges_of(p).enumerate() {
        // The point kept last (before any, the loop's last).
        let Some(&prev) = out.last().or_else(|| p.last()) else {
            break;
        };
        let l = next - prev;
        let len = l.len();
        let off = if len > 1e-12 { (cur - prev).cross(l).abs() / len } else { 0.0 };
        if off > tol || i == 0 {
            out.push(cur);
        }
    }
    out
}
