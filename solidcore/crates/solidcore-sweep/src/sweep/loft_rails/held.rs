//! The plain loft across sections some of whose neighbours are one shape, only shifted.
//!
//! Upstream: none (not in SMLib). Across more than two sections the plain loft takes each control
//! point along one curve through its counterparts in every section. A section far along then
//! moves the loft everywhere: between two equal sections it narrows or widens, though both ask
//! for the same shape (tangency-labs/solidcraft's airfoil: root and middle equal, a smaller tip).
//!
//! [`HeldSections`] is the loft for sections like that: each control point goes from section to
//! section on a cubic of its own (a cubic Hermite), whose slope at a section comes from that
//! section and its two neighbours alone. Between two equal sections every control point moves
//! alike, so the shape is kept, and the loft has one tangent through every section. The first and
//! the last section have a neighbour on one side only: the loft ends there straight, as a natural
//! cubic does, so a bend that ends the loft goes on turning up to its last section. The cubics
//! stay near the straight way from section to section, where the one curve can overshoot: with a
//! short tip shifted far aside, the stations would lag behind a rail and be squeezed narrow to
//! reach it. Where no two neighbours are equal, or all are, there is nothing to hold
//! ([`HeldSections::of`] gives none) and the one curve stays: round a bend it follows the bend
//! more closely.
//!
//! The slopes are the same mix of the two ways beside the section for all of its control points,
//! so curves that meet still meet and a side in one plane in every section stays in it.

use super::invalid;
use crate::error::Result;
use crate::math::{det, Vec3};

/// A section's control points per curve: each its place and its weight (`x, y, z, w`).
pub type SectionPoints = Vec<Vec<[f64; 4]>>;

/// How far two equal sections' control points may be from one shift, relative to the sections'
/// coordinates: the rounding of placing one drawn shape on two planes (a few sums and products
/// of coordinates that size).
const PLACED: f64 = 64.0 * f64::EPSILON;

/// The plain loft across sections with equal neighbours (the module's notes).
#[derive(Clone, Debug)]
pub struct HeldSections {
    sections: Vec<SectionPoints>,
    along: Vec<f64>,
    /// Per section, how much of the slope before it and of the slope after it is its own.
    slopes: Vec<[f64; 2]>,
}

impl HeldSections {
    /// The loft through `sections` at the increasing parameters `along`; `None` where no two
    /// neighbouring sections are equal and only shifted, or all of them are.
    ///
    /// # Errors
    ///
    /// Invalid input for fewer than two sections, a parameter for each not given or not
    /// increasing, or sections whose curves or control points do not pair.
    pub fn of(sections: &[SectionPoints], along: &[f64]) -> Result<Option<Self>> {
        let lead = sections.first().ok_or_else(|| invalid("sections"))?;
        let paired = |s: &SectionPoints| {
            s.len() == lead.len() && s.iter().zip(lead).all(|(a, b)| a.len() == b.len())
        };
        if sections.len() < 2
            || along.len() != sections.len()
            || !sections.iter().all(paired)
            || along.iter().any(|u| !u.is_finite())
            || along.windows(2).any(|w| !matches!(*w, [a, b] if b > a))
        {
            return Err(invalid("a loft's sections do not pair"));
        }
        let equal: Vec<bool> = sections
            .windows(2)
            .map(|w| matches!(w, [a, b] if only_shifted(a, b)))
            .collect();
        if !equal.contains(&true) || equal.iter().all(|e| *e) {
            return Ok(None);
        }
        // the first and the last section take the slope of their one side
        let mut slopes = vec![[0.0, 1.0]];
        for ((s, u), e) in sections
            .windows(3)
            .zip(along.windows(3))
            .zip(equal.windows(2))
        {
            let ([a, b, c], &[ua, ub, uc], &[before, after]) = (s, u, e) else {
                return Err(invalid("sections"));
            };
            slopes.push(match (before, after) {
                (true, false) => [1.0, 0.0],
                (false, true) => [0.0, 1.0],
                _ => shares([a, b, c], ub - ua, uc - ub),
            });
        }
        slopes.push([1.0, 0.0]);
        Ok(Some(Self {
            sections: sections.to_vec(),
            along: along.to_vec(),
            slopes,
        }))
    }

    /// The control points at the loft parameter `v`.
    ///
    /// # Errors
    ///
    /// Invalid input for a `v` that is not a number.
    pub fn at(&self, v: f64) -> Result<SectionPoints> {
        let lead = self.sections.first().ok_or_else(|| invalid("sections"))?;
        if !v.is_finite() {
            return Err(invalid("a loft's parameter"));
        }
        // `v` lies between sections `i` and `i + 1`
        let i = self
            .along
            .partition_point(|u| *u <= v)
            .saturating_sub(1)
            .min(self.sections.len().saturating_sub(2));
        let control = |k: usize, j: usize| {
            let point = |s: usize| self.sections.get(s)?.get(k)?.get(j).copied();
            self.control_point(point, i, v)
                .ok_or_else(|| invalid("sections"))
        };
        lead.iter()
            .enumerate()
            .map(|(k, points)| (0..points.len()).map(|j| control(k, j)).collect())
            .collect()
    }

    /// The control point that is `point(s)` in section `s`, at `v` between the sections `i` and
    /// `i + 1`.
    fn control_point(
        &self,
        point: impl Fn(usize) -> Option<[f64; 4]>,
        i: usize,
        v: f64,
    ) -> Option<[f64; 4]> {
        let place = |s: usize| point(s).map(|[x, y, z, _]| Vec3::new(x, y, z));
        let weight = |s: usize| point(s).map(|[_, _, _, w]| w);
        let width = |s: usize| Some(self.along.get(s + 1)? - self.along.get(s)?);
        let h = width(i)?;
        let t = ((v - self.along.get(i)?) / h).clamp(0.0, 1.0);

        // the slope from section `s` to the next, and the one the loft has at section `s`
        let way = |s: usize| Some((place(s + 1)? - place(s)?) / width(s)?);
        let slope = |s: usize| {
            let &[before, after] = self.slopes.get(s)?;
            let nothing = Vec3::new(0.0, 0.0, 0.0);
            // (a side with no share may have no section)
            let part = |share: f64, s: Option<usize>| {
                if share > 0.0 {
                    Some(way(s?)? * share)
                } else {
                    Some(nothing)
                }
            };
            Some(part(before, s.checked_sub(1))? + part(after, Some(s))?)
        };
        // the first and the last section have a neighbour on one side only: their span ends
        // straight, as a natural cubic does, so a bend that ends the loft goes on turning
        let last = self.sections.len().saturating_sub(1);
        let slope = |s: usize| {
            let inner = match s {
                0 => 1,
                _ if s == last => s.checked_sub(1)?,
                _ => return slope(s),
            };
            let (straight, inner) = (slope(s)?, slope(inner)?);
            // (a span that only shifts stays straight to the last digit)
            Some(if straight == inner {
                straight
            } else {
                straight * 1.5 - inner * 0.5
            })
        };
        let (p, q, ahead) = (place(i)?, place(i + 1)?, way(i)?);
        let (from, to) = (slope(i)?, slope(i + 1)?);
        let at = if from == ahead && to == ahead {
            p + (q - p) * t
        } else {
            let u = 1.0 - t;
            p * ((1.0 + 2.0 * t) * u * u)
                + q * (t * t * (3.0 - 2.0 * t))
                + from * (t * u * u * h)
                + to * (-t * t * u * h)
        };

        let rate = |s: usize| Some((weight(s + 1)? - weight(s)?) / width(s)?);
        let bend = |s: usize| {
            if s == 0 {
                return rate(0);
            }
            if s + 1 == self.sections.len() {
                return rate(s - 1);
            }
            Some(monotone_slope(
                (rate(s - 1)?, width(s - 1)?),
                (rate(s)?, width(s)?),
            ))
        };
        let w = weight_between([weight(i)?, weight(i + 1)?], [bend(i)?, bend(i + 1)?], h, t);
        Some([at.x, at.y, at.z, w])
    }
}

/// How much of the slope before and of the slope after the middle one of three sections, `before`
/// and `after` wide in the loft's parameter, is the loft's slope there. Taken over all control
/// points at once, a slope is one long vector: none where one side does not move or the two point
/// apart, or the weighted mean of the two directions at the harmonic mean of the two lengths.
fn shares([a, b, c]: [&SectionPoints; 3], before: f64, after: f64) -> [f64; 2] {
    let place = |p: &[f64; 4]| Vec3::new(p[0], p[1], p[2]);
    let (mut ll, mut rr, mut lr) = (0.0, 0.0, 0.0);
    let pairs = a.iter().flatten().zip(b.iter().flatten());
    for ((p, q), r) in pairs.zip(c.iter().flatten()) {
        let (p, q, r) = (place(p), place(q), place(r));
        let (l, r) = ((q - p) / before, (r - q) / after);
        ll += l.dot(l);
        rr += r.dot(r);
        lr += l.dot(r);
    }
    if ll > 0.0 && rr > 0.0 && lr >= 0.0 {
        let l = (2.0 * after + before) / det::sqrt(ll);
        let r = (after + 2.0 * before) / det::sqrt(rr);
        [l / (l + r), r / (l + r)]
    } else {
        [0.0; 2]
    }
}

/// The slope a weight has at a section, from the slope and the width on each side: none where it
/// turns, else their weighted harmonic mean, which overshoots neither side.
fn monotone_slope((dl, hl): (f64, f64), (dr, hr): (f64, f64)) -> f64 {
    if dl * dr <= 0.0 {
        return 0.0;
    }
    let (l, r) = (2.0 * hr + hl, hr + 2.0 * hl);
    (l + r) / (l / dl + r / dr)
}

/// The weight `t` (0 to 1) of the way from `a` to `b`, `h` apart, leaving and arriving with the
/// slopes `from` and `to`.
fn weight_between([a, b]: [f64; 2], [from, to]: [f64; 2], h: f64, t: f64) -> f64 {
    if t >= 1.0 {
        // the section's own: a weight far below its neighbour's is lost in the difference
        return b;
    }
    let u = 1.0 - t;
    let ends = (1.0 + 2.0 * t) * u * u * a + t * t * (3.0 - 2.0 * t) * b;
    ends + t * u * u * h * from - t * t * u * h * to
}

/// Whether `b` is `a` shifted: every control point by the same way, within [`PLACED`], and of
/// the same weight.
fn only_shifted(a: &[Vec<[f64; 4]>], b: &[Vec<[f64; 4]>]) -> bool {
    let place = |p: &[f64; 4]| Vec3::new(p[0], p[1], p[2]);
    let pairs = || a.iter().flatten().zip(b.iter().flatten());
    let Some(shift) = pairs().next().map(|(p, q)| place(q) - place(p)) else {
        return false;
    };
    let size = pairs().fold(0.0_f64, |m, (p, q)| {
        m.max(place(p).length()).max(place(q).length())
    });
    pairs().all(|(p, q)| {
        (place(q) - place(p) - shift).length() <= PLACED * size
            && (p[3] - q[3]).abs() <= PLACED * p[3].abs().max(q[3].abs())
    })
}

#[cfg(test)]
mod tests {
    use super::{HeldSections, SectionPoints};
    use crate::math::det;

    /// The square with corners at -7 and 7 as four lines, its corners times `scale`, moved by
    /// `to`.
    fn square(scale: f64, to: [f64; 3]) -> SectionPoints {
        let corner = |x: f64, y: f64| [scale * x + to[0], scale * y + to[1], to[2], 1.0];
        let c = [
            corner(7.0, 7.0),
            corner(-7.0, 7.0),
            corner(-7.0, -7.0),
            corner(7.0, -7.0),
        ];
        vec![
            vec![c[0], c[1]],
            vec![c[1], c[2]],
            vec![c[2], c[3]],
            vec![c[3], c[0]],
        ]
    }

    /// The largest difference between two sections' control points.
    fn off(a: &[Vec<[f64; 4]>], b: &[Vec<[f64; 4]>]) -> f64 {
        a.iter()
            .flatten()
            .flatten()
            .zip(b.iter().flatten().flatten())
            .fold(0.0, |m, (x, y)| m.max((x - y).abs()))
    }

    /// Two equal squares 63 apart, then one of 0.7 their size, 19 further on and 11 aside. The
    /// first span only shifts. In the second, `t` of the way across, the path starts with the
    /// first span's slope, none in x and y and 84 a unit along z (63 over the 0.75 before), 21 over
    /// this 0.25, and ends straight, with no bend at its end: the cubic is `(3 t² - t³) / 2` of the
    /// change in x and y, and `63 + 21 t - 3 t² + t³` in z.
    #[test]
    fn equal_sections_stay_equal_before_a_taper() {
        let at = |z: f64| square(1.0, [0.0, 0.0, z]);
        let tip = square(0.7, [11.0, 0.0, 82.0]);
        let sections = [at(0.0), at(63.0), tip.clone()];
        let held = HeldSections::of(&sections, &[0.0, 0.75, 1.0])
            .unwrap()
            .unwrap();
        for step in 0..=8 {
            let t = f64::from(step) / 8.0;
            assert!(off(&held.at(0.75 * t).unwrap(), &at(63.0 * t)) < 1e-12);
            let s = t * t * (3.0 - t) / 2.0;
            let taper = square(1.0 - 0.3 * s, [11.0 * s, 0.0, 63.0 + 21.0 * t - 2.0 * s]);
            assert!(
                off(&held.at(0.75 + 0.25 * t).unwrap(), &taper) < 1e-11,
                "{t}"
            );
        }
        // the same loft the other way round
        let back = [tip, at(63.0), at(0.0)];
        let back = HeldSections::of(&back, &[0.0, 0.25, 1.0]).unwrap().unwrap();
        for step in 0..=20 {
            let v = f64::from(step) / 20.0;
            assert!(off(&held.at(v).unwrap(), &back.at(1.0 - v).unwrap()) < 1e-11);
        }
    }

    /// Between two runs of equal sections the loft leaves the first and meets the second with
    /// their slope, none in the size: half way it is of the mean size, and a quarter of the way
    /// `3/16 - 2/64 = 5/32` of the change is done.
    #[test]
    fn a_taper_between_two_runs_of_equal_sections() {
        let at = |scale: f64, z: f64| square(scale, [0.0, 0.0, z]);
        let sections = [at(1.0, 0.0), at(1.0, 9.0), at(0.6, 18.0), at(0.6, 27.0)];
        let along = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let held = HeldSections::of(&sections, &along).unwrap().unwrap();
        for (t, scale) in [
            (0.0, 1.0),
            (0.25, 1.0 - 0.4 * 5.0 / 32.0),
            (0.5, 0.8),
            (1.0, 0.6),
        ] {
            let there = held.at((1.0 + t) / 3.0).unwrap();
            assert!(off(&there, &at(scale, 9.0 + 9.0 * t)) < 1e-11, "{t}");
        }
        for (s, v) in sections.iter().zip(along) {
            assert!(off(&held.at(v).unwrap(), s) < 1e-11);
        }
    }

    /// Two equal squares, then two larger ones: through the third, whose neighbours both differ from
    /// it, the loft has one tangent. The corners move by 1.4 and 100 over 0.3 before it, and by 2.1
    /// and 30 over 0.45 after it, so by 14/3 a unit in x and y on both sides. Along z the slope is
    /// the mean of the two directions, weighted 2 · 0.45 + 0.3 to 0.45 + 2 · 0.3, at the harmonic
    /// mean of the two lengths. The weights, 1, 1, 2, and 5, go through each section and never turn.
    #[test]
    fn a_section_between_two_others_has_one_tangent() {
        let at = |scale: f64, z: f64, weight: f64| {
            let mut s = square(scale, [0.0, 0.0, z]);
            s.iter_mut().flatten().for_each(|p| p[3] = weight);
            s
        };
        let sections = [
            at(1.0, 0.0, 1.0),
            at(1.0, 60.0, 1.0),
            at(1.2, 160.0, 2.0),
            at(1.5, 190.0, 5.0),
        ];
        let along = [0.0, 0.25, 0.55, 1.0];
        let held = HeldSections::of(&sections, &along).unwrap().unwrap();
        for (s, v) in sections.iter().zip(along) {
            assert!(off(&held.at(v).unwrap(), s) < 1e-11);
        }
        let aside = 14.0 / 3.0;
        let length = |up: f64| det::sqrt(2.0 * aside * aside + up * up);
        let (before, after) = (100.0 / 0.3, 30.0 / 0.45);
        let (l, r) = (1.2 / length(before), 1.05 / length(after));
        let up = (l * before + r * after) / (l + r);
        let h = 1e-6;
        let [low, there, high] = [-h, 0.0, h].map(|d| held.at(0.55 + d).unwrap()[0][0]);
        for (i, slope) in [(0, aside), (1, aside), (2, up)] {
            assert!(((there[i] - low[i]) / h - slope).abs() < 1e-2, "{i}");
            assert!(((high[i] - there[i]) / h - slope).abs() < 1e-2, "{i}");
        }
        let weights: Vec<f64> = (0..=100)
            .map(|i| held.at(f64::from(i) / 100.0).unwrap()[0][0][3])
            .collect();
        // between the two equal weights they are 1 to rounding
        let rising = weights.windows(2).all(|w| w[0] <= w[1] + 1e-12);
        assert!(rising, "{weights:?}");
    }

    /// A weight far below its neighbour's is still there at its own section.
    #[test]
    fn a_tiny_weight_is_kept_at_its_section() {
        let at = |z: f64, weight: f64| {
            let mut s = square(1.0, [0.0, 0.0, z]);
            s.iter_mut().flatten().for_each(|p| p[3] = weight);
            s
        };
        let sections = [at(0.0, 1.0), at(9.0, 1.0), at(20.0, 1e-20)];
        let held = HeldSections::of(&sections, &[0.0, 0.5, 1.0])
            .unwrap()
            .unwrap();
        let end = held.at(1.0).unwrap();
        assert!(end.iter().flatten().all(|p| p[3] == 1e-20), "{end:?}");
    }

    /// Nothing is held where no neighbours are equal, where all are (the one curve through them
    /// moves every point alike), or where equal sections are not neighbours.
    #[test]
    fn sections_with_nothing_to_hold() {
        let none = |sections: &[SectionPoints]| {
            let along: Vec<f64> = (0..sections.len()).map(|i| i as f64).collect();
            HeldSections::of(sections, &along).unwrap().is_none()
        };
        let at = |scale: f64, x: f64, z: f64| square(scale, [x, 0.0, z]);
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(0.9, 0.0, 9.0),
            at(0.8, 0.0, 23.0)
        ]));
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(1.0, 2.0, 9.0),
            at(1.0, 0.0, 23.0)
        ]));
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(0.9, 0.0, 9.0),
            at(1.0, 0.0, 23.0)
        ]));
        assert!(!none(&[
            at(1.0, 0.0, 0.0),
            at(1.0, 2.0, 9.0),
            at(0.9, 0.0, 23.0)
        ]));
        // equal but for the rounding far from the origin
        let far = |z: f64| square(1.0, [1.0e5 + 0.1 * z, -3.0e5 + 0.3 * z, z]);
        assert!(!none(&[far(0.0), far(7.0), at(0.9, 1.0e5, 23.0)]));
        // the same corners, one weight not
        let mut heavier = at(1.0, 0.0, 9.0);
        heavier[0][0][3] = 1.5;
        assert!(none(&[at(1.0, 0.0, 0.0), heavier, at(0.8, 0.0, 23.0)]));
    }

    #[test]
    fn sections_that_do_not_pair_are_refused() {
        let a = square(1.0, [0.0; 3]);
        let mut short = a.clone();
        short.pop();
        assert!(HeldSections::of(&[a.clone(), short], &[0.0, 1.0]).is_err());
        assert!(HeldSections::of(&[a.clone(), a.clone()], &[0.0]).is_err());
        assert!(HeldSections::of(&[a.clone(), a.clone()], &[0.5, 0.5]).is_err());
        assert!(HeldSections::of(&[a], &[0.0]).is_err());
    }
}
