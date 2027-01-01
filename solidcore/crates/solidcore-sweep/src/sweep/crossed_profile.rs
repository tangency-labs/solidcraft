//! Whether the curves of a sweep's profile cross each other, and how much of the profile a crossing
//! turns over. Not upstream (tangency-labs/solidcraft#42235).
//!
//! Two sides drawn from one point often cross a hair after it, a tangent point a little on the
//! wrong side. A crossing cuts the profile into two lobes that run opposite ways round, and the
//! sweep's volume is the one less the other: right to within twice the smaller. Where that is next
//! to nothing the profile sweeps to what it is drawn round; where it is not, no solid is meant.
//! A lobe hardly wider than the tolerance is next to nothing too, however small the rest is: beside
//! a corner of a small area it is the same hair.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};

use super::skin_flat_walls::SidesMet;

/// The share of the larger lobe up to which the smaller one is next to nothing.
const SLIGHT: f64 = 1e-4;

/// How wide, in tolerances, a lobe is on average that is next to nothing beside any other.
const THIN: f64 = 10.0;

/// The fewest chords a stretch of a curve is measured by; a spline has as many again for each of
/// its knots.
const CHORDS: u32 = 64;

/// How the curves of a profile cross.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Crossed {
    /// They do not.
    No,
    /// Each crossing cuts off a lobe next to nothing beside the rest ([`SLIGHT`], [`THIN`]), or is of curves
    /// that close no loop, which have no lobes.
    Slightly,
    /// Some crossing leaves two lobes that both count.
    Clearly,
}

/// The closed loops of a profile.
pub(super) struct Loops {
    /// For each curve its loop, and whether it runs forward in it.
    of: Vec<Option<(usize, bool)>>,
    /// Each loop's area times its normal.
    areas: Vec<Vec3>,
    /// Within which two ends are one.
    tol: f64,
}

impl Loops {
    /// The loops `curves` close end to end within `tol`, given in any order and either way round.
    ///
    /// # Errors
    ///
    /// Those of the curves' evaluation.
    pub(super) fn of(k: &Kernel, curves: &[Curve], tol: f64) -> Result<Self> {
        let ends = curves
            .iter()
            .map(|c| c.ends(k).map(|e| [e.start, e.end]))
            .collect::<Result<Vec<_>>>()?;
        let mut used = vec![false; curves.len()];
        let (mut of, mut areas) = (vec![None; curves.len()], Vec::new());
        for first in 0..curves.len() {
            if used.get(first).copied().unwrap_or(true) {
                continue;
            }
            if let Some(slot) = used.get_mut(first) {
                *slot = true;
            }
            let Some(&[start, mut at]) = ends.get(first) else {
                continue;
            };
            let mut chain = vec![(first, true)];
            while at.distance(start) > tol {
                let next = (0..curves.len()).rev().find_map(|i| {
                    if used.get(i).copied().unwrap_or(true) {
                        return None;
                    }
                    let &[from, to] = ends.get(i)?;
                    if from.distance(at) <= tol {
                        return Some((i, true, to));
                    }
                    (to.distance(at) <= tol).then_some((i, false, from))
                });
                let Some((i, forward, to)) = next else {
                    break;
                };
                if let Some(slot) = used.get_mut(i) {
                    *slot = true;
                }
                chain.push((i, forward));
                at = to;
            }
            if at.distance(start) > tol {
                continue; // an open profile
            }
            let mut area = Vec3::ZERO;
            for (i, forward) in chain {
                let Some(curve) = curves.get(i) else {
                    continue;
                };
                let ivl = curve.natural_interval();
                let swept = swept_from(k, curve, ivl.min(), ivl.max(), start)?;
                area = if forward { area + swept } else { area - swept };
                if let Some(of) = of.get_mut(i) {
                    *of = Some((areas.len(), forward));
                }
            }
            areas.push(area);
        }
        Ok(Self { of, areas, tol })
    }

    fn area(&self, of: (usize, bool)) -> Vec3 {
        self.areas.get(of.0).copied().unwrap_or(Vec3::ZERO)
    }

    /// How the curves `a` and `b`, each with its place in the profile, cross where they `met`.
    ///
    /// # Errors
    ///
    /// Those of the curves' evaluation.
    pub(super) fn crossed(
        &self,
        k: &Kernel,
        (at_a, a): (usize, &Curve),
        (at_b, b): (usize, &Curve),
        SidesMet { crossings, joints }: SidesMet,
    ) -> Result<Crossed> {
        let of = |at: usize| self.of.get(at).copied().flatten();
        let (Some(of_a), Some(of_b)) = (of(at_a), of(at_b)) else {
            return Ok(Crossed::Slightly);
        };
        // the places the two curves share, along `a`, and whether each is a crossing
        let mut shared: Vec<([f64; 2], bool)> = crossings.into_iter().map(|c| (c, true)).collect();
        shared.extend(joints.into_iter().map(|j| (j, false)));
        shared.sort_by(|&([x, _], _), &([y, _], _)| x.total_cmp(&y));
        // for each two neighbours, whether next to nothing lies between the curves from one to the other
        let mut slight = Vec::new();
        for pair in shared.windows(2) {
            let &[([a0, b0], first), ([a1, b1], second)] = pair else {
                continue;
            };
            let from = point(k, a, a0)?;
            let lobe = swept_from(k, a, a0, a1, from)? + swept_from(k, b, b1, b0, from)?;
            let across = from.distance(point(k, a, a1)?);
            let thin = lobe.length() <= THIN * self.tol * across;
            let (smaller, larger) = if of_a.0 != of_b.0 {
                let [of_a, of_b] = [self.area(of_a), self.area(of_b)].map(Vec3::length);
                (lobe.length(), of_a.min(of_b))
            } else if first && second {
                (lobe.length(), self.area(of_a).length())
            } else {
                // the loop with `a` forward, as the lobe has it, less the lobe
                let whole = self.area(of_a);
                let rest = if of_a.1 { whole - lobe } else { -whole - lobe };
                let (lobe, rest) = (lobe.length(), rest.length());
                (lobe.min(rest), lobe.max(rest))
            };
            slight.push(thin || smaller <= SLIGHT * larger);
        }
        let is_slight = |i: usize| slight.get(i).copied().unwrap_or(false);
        let clear = (shared.iter().enumerate())
            .any(|(i, &(_, crosses))| crosses && !is_slight(i) && !(i > 0 && is_slight(i - 1)));
        Ok(if clear {
            Crossed::Clearly
        } else {
            Crossed::Slightly
        })
    }
}

fn point(k: &Kernel, curve: &Curve, t: f64) -> Result<Point3> {
    let at = curve.evaluate(k, t, 0, true, false)?;
    Ok(at.first().copied().unwrap_or(Vec3::ZERO))
}

/// The area, times its normal, the line from `apex` to a point of `curve` sweeps as the point runs
/// from `t0` to `t1`.
fn swept_from(k: &Kernel, curve: &Curve, t0: f64, t1: f64, apex: Point3) -> Result<Vec3> {
    let knots = match curve.kind() {
        CurveKind::BSpline(c) => c.knots(None)?.0.len(),
        _ => 1,
    };
    let chords = CHORDS.saturating_mul(u32::try_from(knots).unwrap_or(1).max(1));
    let mut twice = Vec3::ZERO;
    let mut last = point(k, curve, t0)? - apex;
    for i in 1..=chords {
        let next = point(
            k,
            curve,
            t0 + (t1 - t0) * (f64::from(i) / f64::from(chords)),
        )? - apex;
        twice += last.cross(next);
        last = next;
    }
    Ok(twice * 0.5)
}
