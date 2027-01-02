//! Two open rims (edge chains given as points in the order each runs) paired square across, as a
//! blend between them places its cross-sections ([`square_pairing`], [`Pairing`]); the way a side
//! leaves its face within the plane of such a cross-section ([`section_leave`]), or on the side of
//! a direction ([`side_towards`]), and the direction it leaves in as a whole ([`leaves_from`]); and
//! how far a rim and the direction it is left in turn between neighbouring points ([`turning`]).

use cad_values::Vec3;

use crate::det::DetMath as _;
use crate::vec_geom::Vec3Geom;

/// Cells of mean arclength the pairing is shaped on.
pub const PAIRING_CELLS: usize = 4096;
/// How far either side a chain's direction is averaged for the spine, in gaps: a section plane
/// square to the spine then turns slowly enough to pivot outside the blend.
pub const SPINE_REACH: f64 = 1.0;
/// How fast one chain's arclength may run ahead of the other's, per unit of their mean: 1.2 keeps
/// each chain moving at least a quarter as fast as the other.
pub const PAIRING_SLOPE: f64 = 1.2;
/// How far either side a chain's turning is averaged for its share of the spine, in gaps.
pub const TURN_REACH: f64 = 2.0;
/// Turning per gap (radians) below which a chain counts as straight: two such chains share the
/// spine equally, and one that turns faster takes it over as the square of its turning.
pub const TURN_FLOOR: f64 = 0.3;
/// How wide the pairing is smoothed, in gaps: wider washes out the fan through a shorter bend.
pub const PAIRING_SMOOTH: f64 = 0.5;
/// A section plane must cross the chain at least this steeply (sin 30 degrees) to set how a
/// side leaves: flatter, the side leaves square to the chain.
pub const SECTION_ACROSS: f64 = 0.5;
/// How far from its ends, in gaps, a section plane turns from square to the spine to square to each
/// side's own chain ([`Pairing::square_at_ends`]).
pub const END_REACH: f64 = 1.0;
/// How far a square partner's chord may lean off square to either chain's own direction, as the
/// sine of the angle (45 degrees): a chord running nearer along a chain than across it pairs
/// nothing.
pub const PARTNER_LEAN: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The square partner on `b` of each point of `a` that has one, as (arclength on `a`, on `b`):
/// the nearest point of `b` whose chord from it runs square to the sum of the two chains'
/// directions there. Where one chain's direction outweighs the other's, a chord square to it
/// also reaches far along the other chain; the nearest is the rib. `da`, `db` are the chains'
/// directions at their points, `sa`, `sb` the arclengths.
fn square_partners(
    a: &[Vec3],
    da: &[Vec3],
    sa: &[f64],
    b: &[Vec3],
    db: &[Vec3],
    sb: &[f64],
) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for ((p, d), &s) in a.iter().zip(da).zip(sa) {
        let off: Vec<f64> = b
            .iter()
            .zip(db)
            .map(|(q, e)| (*q - *p).dot(*d + *e))
            .collect();
        let nearest = off
            .windows(2)
            .zip(b.windows(2).zip(sb.windows(2)))
            .filter_map(|(f, (q, t))| {
                let (&f0, &f1, &q0, &q1, &t0, &t1) = (
                    f.first()?,
                    f.get(1)?,
                    q.first()?,
                    q.get(1)?,
                    t.first()?,
                    t.get(1)?,
                );
                (f0 <= 0.0 && f1 > 0.0).then(|| {
                    let x = f0 / (f0 - f1);
                    ((q0 + (q1 - q0) * x).dist(*p), t0 + (t1 - t0) * x)
                })
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, t)) = nearest {
            out.push((s, t));
        }
    }
    out
}

/// Two open chains paired across: `a` and `b` are points along the chains in the order each
/// runs. Each pair's chord runs square to the chains' mean direction there, so a chain that turns
/// or climbs where the other does not still meets it straight across; equal fractions pair points
/// that drift apart along the chains. Where a chain bends tighter than the gap, its square
/// partners fold back on the other chain: there one chain runs ahead of the other no faster than
/// [`PAIRING_SLOPE`] allows, through the middle of the fold. The first points pair, and the last:
/// where one chain runs on past the other, the pairs swing from square to those ends over three
/// times the overhang. "Square" is to a spine that leans to the chain turning faster
/// ([`TURN_FLOOR`], turning averaged over [`TURN_REACH`] gaps): opposite a straight chain the
/// pairs leave a bend nearly square to it and fan out or bunch on the straight one. Each chain's
/// direction is averaged over [`SPINE_REACH`] gaps for the spine: a spine that turned with a bend
/// tighter than the gap would turn the section planes about a line between the chains, and
/// neighbouring sections would cross there. Near a bend that spine follows the bent chain, so a
/// chord square to it can reach far along the straight chain: a partner whose chord leans more
/// than 45 degrees off square to either chain's own direction ([`PARTNER_LEAN`]) pairs nothing.
/// The pairing is then smoothed over [`PAIRING_SMOOTH`] gaps, the swings to the ends kept as they
/// are. `None` when the chains do not run side by side.
#[must_use]
pub fn square_pairing(a: &[Vec3], b: &[Vec3]) -> Option<Pairing> {
    let along = |p: &[Vec3]| -> Vec<f64> {
        std::iter::once(0.0)
            .chain(p.windows(2).scan(0.0, |s, w| {
                *s += w.first().zip(w.get(1)).map_or(0.0, |(x, y)| x.dist(*y));
                Some(*s)
            }))
            .collect()
    };
    let directions = |p: &[Vec3]| -> Option<Vec<Vec3>> {
        (0..p.len())
            .map(|i| {
                (*p.get((i + 1).min(p.len().saturating_sub(1)))? - *p.get(i.saturating_sub(1))?)
                    .normalized()
            })
            .collect()
    };
    let (sa, sb) = (along(a), along(b));
    let (la, lb) = (*sa.last()?, *sb.last()?);
    let (ua, ub) = (directions(a)?, directions(b)?);
    if !(la > 0.0 && lb > 0.0) {
        return None;
    }
    let mut chords: Vec<f64> = square_partners(a, &ua, &sa, b, &ub, &sb)
        .into_iter()
        .filter_map(|(s, t)| Some(point_at(a, &sa, s)?.dist(point_at(b, &sb, t)?)))
        .collect();
    chords.sort_by(f64::total_cmp);
    let gap = *chords.get(chords.len() / 2)?;
    let smoothed = |d: &[Vec3], at: &[f64]| -> Option<Vec<Vec3>> {
        let part = |f: fn(&Vec3) -> f64| {
            averaged(
                &d.iter().map(f).collect::<Vec<f64>>(),
                at,
                SPINE_REACH * gap,
            )
        };
        let (x, y, z) = (part(|v| v.x)?, part(|v| v.y)?, part(|v| v.z)?);
        x.iter()
            .zip(&y)
            .zip(&z)
            .map(|((x, y), z)| Vec3::new(*x, *y, *z).normalized())
            .collect()
    };
    let weighed = |d: &[Vec3], at: &[f64]| -> Option<Vec<Vec3>> {
        let rates = averaged(&turning_rates(d, at)?, at, TURN_REACH * gap)?;
        smoothed(d, at)?
            .iter()
            .zip(rates)
            .map(|(v, k)| Some(*v * ((k * gap) * (k * gap) + TURN_FLOOR * TURN_FLOOR)))
            .collect()
    };
    let (da, db) = (weighed(&ua, &sa)?, weighed(&ub, &sb)?);
    let across = |&(s, t): &(f64, f64)| -> bool {
        let (Some(pa), Some(pb)) = (point_at(a, &sa, s), point_at(b, &sb, t)) else {
            return false;
        };
        let chord = pb - pa;
        let most = PARTNER_LEAN * chord.len();
        [point_at(&ua, &sa, s), point_at(&ub, &sb, t)]
            .into_iter()
            .all(|u| {
                u.and_then(Vec3Geom::normalized)
                    .is_none_or(|u| chord.dot(u).abs() <= most)
            })
    };
    // Square partners found from both chains, as (mean arclength, how far `b`'s arclength runs
    // ahead of `a`'s): a fold shows as several values at one mean.
    let mut square: Vec<(f64, f64)> = square_partners(a, &da, &sa, b, &db, &sb)
        .into_iter()
        .chain(
            square_partners(b, &db, &sb, a, &da, &sa)
                .into_iter()
                .map(|(t, s)| (s, t)),
        )
        .filter(across)
        .map(|(s, t)| (0.5 * (s + t), t - s))
        .collect();
    square.sort_by(|x, y| x.0.total_cmp(&y.0));
    if square.len() < 2 {
        return None;
    }
    let (&(m0, d0), &(m1, d1)) = (square.first()?, square.last()?);
    let ahead = |m: f64| -> Option<f64> {
        if m <= m0 {
            return Some(d0);
        }
        if m >= m1 {
            return Some(d1);
        }
        let k = square
            .partition_point(|x| x.0 < m)
            .max(1)
            .min(square.len() - 1);
        let (&(ma, xa), &(mb, xb)) = (square.get(k - 1)?, square.get(k)?);
        Some(if mb > ma {
            xa + (xb - xa) * (m - ma) / (mb - ma)
        } else {
            xa
        })
    };
    let total = 0.5 * (la + lb);
    let (lead_in, lead_out) = (-d0, lb - la - d1);
    let (run_in, run_out) = (3.0 * lead_in.abs(), 3.0 * lead_out.abs());
    if run_in + run_out >= total {
        return None;
    }
    let swing = |x: f64, run: f64| if run > 0.0 { ease(x / run) } else { 1.0 };
    let cell = total / PAIRING_CELLS as f64;
    let leads: Vec<f64> = (0..=PAIRING_CELLS)
        .map(|k| {
            let m = cell * k as f64;
            lead_in * (1.0 - swing(m, run_in)) + lead_out * (1.0 - swing(total - m, run_out))
        })
        .collect();
    let target: Vec<f64> = leads
        .iter()
        .enumerate()
        .map(|(k, lead)| Some(ahead(cell * k as f64)? + lead))
        .collect::<Option<_>>()?;
    // The mean of the highest curve under the target and the lowest over it whose slope stays
    // within the limit: the target itself where it is that gentle, the middle of a fold where not.
    let rise = PAIRING_SLOPE * cell;
    let (mut under, mut over) = (target.clone(), target);
    let n = under.len();
    for pass in [false, true] {
        let order: Vec<usize> = if pass {
            (0..n.saturating_sub(1)).rev().collect()
        } else {
            (1..n).collect()
        };
        for k in order {
            let near = if pass { k + 1 } else { k - 1 };
            let (Some(&u), Some(&o)) = (under.get(near), over.get(near)) else {
                continue;
            };
            if let Some(x) = under.get_mut(k) {
                *x = x.min(u + rise);
            }
            if let Some(x) = over.get_mut(k) {
                *x = x.max(o - rise);
            }
        }
    }
    let middle: Vec<f64> = under
        .iter()
        .zip(&over)
        .zip(&leads)
        .map(|((u, o), lead)| 0.5 * (u + o) - lead)
        .collect();
    let half = (1..PAIRING_CELLS)
        .take_while(|h| (2 * h + 1) as f64 * cell <= PAIRING_SMOOTH * gap)
        .count();
    let mut d: Vec<f64> = box_smoothed(&middle, half, 3)?
        .iter()
        .zip(&leads)
        .map(|(x, lead)| x + lead)
        .collect();
    let (e0, e1) = (-*d.first()?, lb - la - *d.last()?);
    for (k, x) in d.iter_mut().enumerate() {
        let f = k as f64 / PAIRING_CELLS as f64;
        *x += e0 * (1.0 - f) + e1 * f;
    }
    // The longer of the two chains' steps along the cells, summed.
    let measure: Vec<f64> = std::iter::once(0.0)
        .chain(d.windows(2).scan(0.0, |w, pair| {
            let step = pair
                .first()
                .zip(pair.get(1))
                .map_or(cell, |(x, y)| 0.5 * (y - x));
            *w += (cell - step).abs().max((cell + step).abs());
            Some(*w)
        }))
        .collect();
    Some(Pairing {
        cell,
        ahead: d,
        measure,
        lengths: [la, lb],
        along: [sa, sb],
        directions: [da, db],
        own: [true_at_ends(ua)?, true_at_ends(ub)?],
        end_reach: END_REACH * gap,
    })
}

/// Two open chains paired square across ([`square_pairing`]): how far the second runs `ahead` of
/// the first at equal steps `cell` of their mean arclength, and the pairing's `measure` there: the
/// longer of the two chains' steps, summed. Stations even in that measure space neither chain
/// wider than the even spacing. With the chains' `lengths`, their points' arclengths (`along`) and
/// directions there, each scaled by its chain's share of the spine (`directions`) and as the chain
/// itself runs (`own`), and how far from an end its own direction counts (`end_reach`).
#[derive(Clone, Debug)]
pub struct Pairing {
    cell: f64,
    ahead: Vec<f64>,
    measure: Vec<f64>,
    lengths: [f64; 2],
    along: [Vec<f64>; 2],
    directions: [Vec<Vec3>; 2],
    own: [Vec<Vec3>; 2],
    end_reach: f64,
}

impl Pairing {
    /// The arclengths along both chains at cell `k` and `f` of the way to the next.
    fn arclengths(&self, k: usize, f: f64) -> Option<[f64; 2]> {
        let (xa, xb) = (
            *self.ahead.get(k)?,
            *self.ahead.get(k + 1).or_else(|| self.ahead.get(k))?,
        );
        let (m, x) = (self.cell * (k as f64 + f), xa + (xb - xa) * f);
        let [la, lb] = self.lengths;
        Some([(m - 0.5 * x).clamp(0.0, la), (m + 0.5 * x).clamp(0.0, lb)])
    }

    /// The pairs at `fractions` (rising from 0 to 1) of the measure, as fractions of each chain's
    /// length, and each pair's spine: the chains' directions summed by their shares, which its
    /// section plane runs square to. `None` unless both chains' fractions rise strictly.
    #[must_use]
    pub fn pairs(&self, fractions: &[f64]) -> Option<(Vec<[f64; 2]>, Vec<Vec3>)> {
        let ([la, lb], w) = (self.lengths, &self.measure);
        let (longest, n) = (*w.last()?, w.len());
        let (mut out, mut spine) = (Vec::new(), Vec::new());
        let (mut prev_s, mut prev_t) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &fraction in fractions {
            let [s, t] = if fraction <= 0.0 {
                [0.0, 0.0]
            } else if fraction >= 1.0 {
                [la, lb]
            } else {
                let target = longest * fraction;
                let k = w.partition_point(|x| *x < target).max(1).min(n - 1);
                let j = k.checked_sub(1)?;
                let (&wa, &wb) = (w.get(j)?, w.get(k)?);
                let f = if wb > wa {
                    ((target - wa) / (wb - wa)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.arclengths(j, f)?
            };
            if !(s > prev_s && t > prev_t) {
                return None;
            }
            (prev_s, prev_t) = (s, t);
            out.push([s / la, t / lb]);
            let ([sa, sb], [da, db]) = (&self.along, &self.directions);
            spine.push((point_at(da, sa, s)? + point_at(db, sb, t)?).normalized()?);
        }
        Some((out, spine))
    }

    /// What each side's section plane runs square to at `pairs` with the spines `spine`
    /// ([`Self::pairs`]): the spine, turning to the side's own chain over the last [`END_REACH`]
    /// gaps to an end. The spine there says how the chains turn on this side of the end, and a
    /// blend that carries on past it has only the end in common.
    #[must_use]
    pub fn square_at_ends(&self, pairs: &[[f64; 2]], spine: &[Vec3]) -> Option<Vec<[Vec3; 2]>> {
        let side = |k: usize, at: &[f64; 2], spine: Vec3| -> Option<Vec3> {
            let length = *self.lengths.get(k)?;
            let s = at.get(k)? * length;
            let own = point_at(self.own.get(k)?, self.along.get(k)?, s)?.normalized()?;
            let share = ease(s.min(length - s) / self.end_reach);
            (own * (1.0 - share) + spine * share).normalized()
        };
        pairs
            .iter()
            .zip(spine)
            .map(|(at, spine)| Some([side(0, at, *spine)?, side(1, at, *spine)?]))
            .collect()
    }

    /// The fraction of the measure where chain `side` (0: the first, 1: the second) reaches
    /// `fraction` of its length.
    #[must_use]
    pub fn measure_at(&self, side: usize, fraction: f64) -> Option<f64> {
        let target = fraction * self.lengths.get(side)?;
        let reach = |k: usize| self.arclengths(k, 0.0).and_then(|l| l.get(side).copied());
        let n = self.measure.len();
        let k = (1..n)
            .find(|k| reach(*k).is_some_and(|x| x >= target))
            .unwrap_or_else(|| n.saturating_sub(1));
        let j = k.checked_sub(1)?;
        let (lo, hi, wa, wb) = (
            reach(j)?,
            reach(k)?,
            *self.measure.get(j)?,
            *self.measure.get(k)?,
        );
        let f = if hi > lo {
            ((target - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((wa + (wb - wa) * f) / self.measure.last()?)
    }
}

/// The point at arclength `s` along the polyline `p` whose points lie at arclengths `at`.
fn point_at(p: &[Vec3], at: &[f64], s: f64) -> Option<Vec3> {
    let k = at
        .partition_point(|x| *x < s)
        .max(1)
        .min(p.len().max(2) - 1);
    let (&s0, &s1, &p0, &p1) = (at.get(k - 1)?, at.get(k)?, p.get(k - 1)?, p.get(k)?);
    let f = if s1 > s0 {
        ((s - s0) / (s1 - s0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some(p0 + (p1 - p0) * f)
}

/// How fast the directions `d` (unit, at arclengths `at`) turn at each point, per unit length:
/// the mean over the steps either side of it.
fn turning_rates(d: &[Vec3], at: &[f64]) -> Option<Vec<f64>> {
    let steps: Vec<f64> = d
        .windows(2)
        .zip(at.windows(2))
        .map(|(v, s)| {
            let (Some(p), Some(q), Some(s0), Some(s1)) = (v.first(), v.get(1), s.first(), s.get(1))
            else {
                return 0.0;
            };
            if s1 > s0 { p.dist(*q) / (s1 - s0) } else { 0.0 }
        })
        .collect();
    (0..d.len())
        .map(|i| {
            let near: Vec<f64> = [i.checked_sub(1), Some(i)]
                .into_iter()
                .flatten()
                .filter_map(|k| steps.get(k).copied())
                .collect();
            Some(if near.is_empty() {
                0.0
            } else {
                near.iter().sum::<f64>() / near.len() as f64
            })
        })
        .collect()
}

/// 0 up to `x` = 0, 1 from `x` = 1, and level at both.
fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The directions `d` of a chain's points, each read across its neighbours, with the first and last
/// made the chain's own at its ends: those are read along one chord, whose middle runs that way, so
/// the chain at its end runs as the point beside it mirrored in that chord.
fn true_at_ends(mut d: Vec<Vec3>) -> Option<Vec<Vec3>> {
    let mirrored = |d: Vec3, chord: Vec3| chord * (2.0 * d.dot(chord)) - d;
    let first = mirrored(*d.get(1)?, *d.first()?);
    let last = mirrored(*d.get(d.len().checked_sub(2)?)?, *d.last()?);
    (*d.first_mut()?, *d.last_mut()?) = (first, last);
    Some(d)
}

/// Each of `values` (at arclengths `at`) averaged with those within `reach` of it, weighed down
/// linearly with the distance.
fn averaged(values: &[f64], at: &[f64], reach: f64) -> Option<Vec<f64>> {
    if reach.is_nan() || reach <= 0.0 {
        return Some(values.to_vec());
    }
    let (mut lo, mut hi) = (0, 0);
    at.iter()
        .map(|&x| {
            while at.get(lo).is_some_and(|y| *y < x - reach) {
                lo += 1;
            }
            while at.get(hi).is_some_and(|y| *y <= x + reach) {
                hi += 1;
            }
            let (sum, weight) = (lo..hi)
                .filter_map(|k| Some((*values.get(k)?, 1.0 - (at.get(k)? - x).abs() / reach)))
                .fold((0.0, 0.0), |(s, w), (v, f)| (s + v * f, w + f));
            (weight > 0.0).then(|| sum / weight)
        })
        .collect()
}

/// `x` averaged `passes` times over windows of `half` either side, the ends held beyond the
/// first and last values.
fn box_smoothed(x: &[f64], half: usize, passes: usize) -> Option<Vec<f64>> {
    let (&first, &last) = (x.first()?, x.last()?);
    let width = (2 * half + 1) as f64;
    let mut out = x.to_vec();
    for _ in 0..passes {
        let padded = std::iter::repeat_n(first, half)
            .chain(out.iter().copied())
            .chain(std::iter::repeat_n(last, half));
        let sums: Vec<f64> = std::iter::once(0.0)
            .chain(padded.scan(0.0, |s, v| {
                *s += v;
                Some(*s)
            }))
            .collect();
        out = (0..x.len())
            .map(|i| Some((sums.get(i + 2 * half + 1)? - sums.get(i)?) / width))
            .collect::<Option<_>>()?;
    }
    Some(out)
}

/// How a side leaves its face (unit normal `n`) within the section plane (unit `normal`): along
/// the line the face's tangent plane shares with it, on the side `other` points to. `None` when
/// the section plane lies within 30 degrees of the chain's direction `tangent`, of any length
/// ([`SECTION_ACROSS`]), where that line would run nearly along the chain, or `tangent` is zero.
#[must_use]
pub fn section_leave(n: Vec3, normal: Vec3, tangent: Vec3, other: Vec3) -> Option<Vec3> {
    if tangent.normalized()?.dot(normal).abs() < SECTION_ACROSS {
        return None;
    }
    Some(side_towards(n.cross(normal).normalized()?, other))
}

/// `w` or its opposite, whichever points to the side `other` does (`w` where `other` is square
/// to it).
#[must_use]
pub fn side_towards(w: Vec3, other: Vec3) -> Vec3 {
    if w.dot(other) < 0.0 { w * -1.0 } else { w }
}

/// The unit directions a blend leaves two rims in, from the middle of each (`mids`): to the point
/// of `align` for it, else to the other's middle. `None` where a rim has no such direction, its
/// point lying on its middle.
#[must_use]
pub fn leaves_from(mids: [Vec3; 2], align: Option<[Vec3; 2]>) -> Option<[Vec3; 2]> {
    let [a, b] = mids;
    let [p, q] = align.unwrap_or([b, a]);
    Some([(p - a).normalized()?, (q - b).normalized()?])
}

/// How far a chain turns between each two neighbouring `points` along it (radians): its
/// direction's turn, the turn at a point shared by the lengths either side of it, plus the turn
/// of the direction it is left in (`leaves`, one per point) when there is one at every point.
#[must_use]
pub fn turning(points: &[Vec3], leaves: Option<&[Vec3]>) -> Vec<f64> {
    let angle = |a: Vec3, b: Vec3| a.cross(b).len().det_atan2(a.dot(b));
    let mut turn = vec![0.0; points.len().saturating_sub(1)];
    let chords: Vec<Option<Vec3>> = points
        .windows(2)
        .map(|w| {
            w.first()
                .zip(w.get(1))
                .and_then(|(a, b)| (*b - *a).normalized())
        })
        .collect();
    for (k, w) in chords.windows(2).enumerate() {
        if let (Some(Some(d0)), Some(Some(d1))) = (w.first(), w.get(1)) {
            let half = angle(*d0, *d1) / 2.0;
            turn.iter_mut().skip(k).take(2).for_each(|t| *t += half);
        }
    }
    if let Some(leaves) = leaves.filter(|l| l.len() == points.len()) {
        for (t, w) in turn.iter_mut().zip(leaves.windows(2)) {
            if let (Some(a), Some(b)) = (w.first(), w.get(1)) {
                *t += angle(*a, *b);
            }
        }
    }
    turn
}
