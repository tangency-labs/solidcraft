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
    /// Each closed loop's ordered `(curve_index, forward)` chain.
    chains: Vec<Vec<(usize, bool)>>,
    /// For each curve its `(loop_index, position_in_chain, forward)`.
    of: Vec<Option<(usize, usize, bool)>>,
    /// Each loop's area times its normal.
    areas: Vec<Vec3>,
    /// Each curve's endpoints `[start, end]`.
    ends: Vec<[Point3; 2]>,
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
        let (mut chains, mut of, mut areas) = (Vec::new(), vec![None; curves.len()], Vec::new());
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
            let loop_idx = areas.len();
            let mut area = Vec3::ZERO;
            for (pos, &(i, forward)) in chain.iter().enumerate() {
                let Some(curve) = curves.get(i) else {
                    continue;
                };
                let ivl = curve.natural_interval();
                let swept = swept_from(k, curve, ivl.min(), ivl.max(), start)?;
                area = if forward { area + swept } else { area - swept };
                if let Some(of) = of.get_mut(i) {
                    *of = Some((loop_idx, pos, forward));
                }
            }
            chains.push(chain);
            areas.push(area);
        }
        Ok(Self {
            chains,
            of,
            areas,
            ends,
            tol,
        })
    }

    fn area(&self, loop_idx: usize) -> Vec3 {
        self.areas.get(loop_idx).copied().unwrap_or(Vec3::ZERO)
    }

    fn end_point(&self, curve_idx: usize, at_max: bool) -> Point3 {
        self.ends.get(curve_idx).map_or(
            Point3::ZERO,
            |&[start, end]| if at_max { end } else { start },
        )
    }

    /// The closed sub-loop swept forward along `loop_idx` from `(pos_a, t_a)` on `a`, through any
    /// intermediate curves in the loop, to `(pos_b, t_b)` on `b`, returning `(area_vec, half_perim)`.
    fn subloop_lobe(
        &self,
        k: &Kernel,
        curves: &[Curve],
        loop_idx: usize,
        from_side: (usize, bool, usize, &Curve, f64),
        to_side: (usize, bool, usize, &Curve, f64),
    ) -> Result<(Vec3, f64)> {
        let (pos_a, fwd_a, at_a, a, t_a) = from_side;
        let (pos_b, fwd_b, at_b, b, t_b) = to_side;
        let apex = point(k, a, t_a)?;
        let ivl_a = a.natural_interval();
        let a_end = if fwd_a { ivl_a.max() } else { ivl_a.min() };
        let mut lobe = swept_from(k, a, t_a, a_end, apex)?;
        let mut perim = apex.distance(self.end_point(at_a, fwd_a));
        if let Some(chain) = self.chains.get(loop_idx) {
            let len = chain.len();
            for step in 1..len {
                let sum = pos_a.saturating_add(step);
                let pos = sum.checked_sub(len).unwrap_or(sum);
                if pos == pos_b {
                    break;
                }
                let Some(&(ci, fwd_c)) = chain.get(pos) else {
                    continue;
                };
                let Some(curve) = curves.get(ci) else {
                    continue;
                };
                let ivl = curve.natural_interval();
                let (t0, t1) = if fwd_c {
                    (ivl.min(), ivl.max())
                } else {
                    (ivl.max(), ivl.min())
                };
                lobe += swept_from(k, curve, t0, t1, apex)?;
                if let Some(&[s, e]) = self.ends.get(ci) {
                    perim += s.distance(e);
                }
            }
        }
        let ivl_b = b.natural_interval();
        let b_start = if fwd_b { ivl_b.min() } else { ivl_b.max() };
        lobe += swept_from(k, b, b_start, t_b, apex)?;
        perim += self.end_point(at_b, !fwd_b).distance(apex);
        Ok((lobe, 0.5 * perim))
    }

    fn is_slight_lobe(&self, loop_idx: usize, lobe: Vec3, span: f64) -> bool {
        let rest = self.area(loop_idx) - lobe;
        let (lobe_area, rest_area) = (lobe.length(), rest.length());
        let (smaller, larger) = (lobe_area.min(rest_area), lobe_area.max(rest_area));
        lobe_area <= THIN * self.tol * span || smaller <= SLIGHT * larger
    }

    /// How the curves `a` and `b`, each with its place in the profile, cross where they `met`.
    ///
    /// # Errors
    ///
    /// Those of the curves' evaluation.
    pub(super) fn crossed(
        &self,
        k: &Kernel,
        curves: &[Curve],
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
                let [of_a, of_b] = [self.area(of_a.0), self.area(of_b.0)].map(Vec3::length);
                (lobe.length(), of_a.min(of_b))
            } else if first && second {
                (lobe.length(), self.area(of_a.0).length())
            } else {
                // the loop with `a` forward, as the lobe has it, less the lobe
                let whole = self.area(of_a.0);
                let rest = if of_a.2 { whole - lobe } else { -whole - lobe };
                let (lobe, rest) = (lobe.length(), rest.length());
                (lobe.min(rest), lobe.max(rest))
            };
            slight.push(thin || smaller <= SLIGHT * larger);
        }
        let is_slight = |i: usize| slight.get(i).copied().unwrap_or(false);
        let ivl_a = a.natural_interval();
        let ivl_b = b.natural_interval();
        let (a_fwd_start, a_fwd_end) = if of_a.2 {
            (ivl_a.min(), ivl_a.max())
        } else {
            (ivl_a.max(), ivl_a.min())
        };
        let (b_fwd_start, b_fwd_end) = if of_b.2 {
            (ivl_b.min(), ivl_b.max())
        } else {
            (ivl_b.max(), ivl_b.min())
        };
        let between = |x: f64, t0: f64, t1: f64| x > t0.min(t1) && x < t0.max(t1);
        for (i, &([a0, b0], crosses)) in shared.iter().enumerate() {
            if !crosses || is_slight(i) || (i > 0 && is_slight(i - 1)) {
                continue;
            }
            if of_a.0 == of_b.0 {
                // Two curves in the same loop may be separated by short intermediate segments
                // rather than meeting at a direct joint; check either simple sub-loop cut off by
                // this crossing when no other crossing of `a` and `b` lies inside it.
                let a_to_b_simple = !shared.iter().enumerate().any(|(j, &([ax, bx], other))| {
                    j != i && other && (between(ax, a0, a_fwd_end) || between(bx, b_fwd_start, b0))
                });
                if a_to_b_simple {
                    let (lobe, span) = self.subloop_lobe(
                        k,
                        curves,
                        of_a.0,
                        (of_a.1, of_a.2, at_a, a, a0),
                        (of_b.1, of_b.2, at_b, b, b0),
                    )?;
                    if self.is_slight_lobe(of_a.0, lobe, span) {
                        continue;
                    }
                }
                let b_to_a_simple = !shared.iter().enumerate().any(|(j, &([ax, bx], other))| {
                    j != i && other && (between(bx, b0, b_fwd_end) || between(ax, a_fwd_start, a0))
                });
                if b_to_a_simple {
                    let (lobe, span) = self.subloop_lobe(
                        k,
                        curves,
                        of_a.0,
                        (of_b.1, of_b.2, at_b, b, b0),
                        (of_a.1, of_a.2, at_a, a, a0),
                    )?;
                    if self.is_slight_lobe(of_a.0, lobe, span) {
                        continue;
                    }
                }
            }
            return Ok(Crossed::Clearly);
        }
        Ok(Crossed::Slightly)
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
