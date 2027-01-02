//! Profile loops whose segments carry the profile segments they come from, through every way the
//! builders reshape a loop before building (turning it round, re-seaming a circle, matching it to
//! another section, or re-splitting it to match another section when the matching would make
//! too many segments). The body history's profile numbers (`FaceOrigin::Profile` in the record's
//! history) are defined here: the segments of the caller's regions in order, each region its outer
//! loop and then its holes ([`profile_loops`]). Plain bookkeeping on profiles, shared by every
//! kernel's builders and the features that build faces themselves.

use crate::prelude::*;
use std::collections::BTreeSet;

use cad_values::{Loop2, Region2, Seg2, Vec2};

/// The loops of `regions` in profile order: each region's outer loop, then its holes.
pub fn profile_loops(regions: &[Region2]) -> impl Iterator<Item = &Loop2> {
    regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
}

/// A loop with, for each of its segments, the profile segments it runs over (one, until the loop
/// is re-split; a segment split in two leaves both pieces over it).
#[derive(Clone, Debug)]
pub struct NumberedLoop {
    /// The loop.
    pub lp: Loop2,
    /// For each of its segments, the profile segments it runs over.
    pub from: Vec<Vec<usize>>,
}

/// A region of numbered loops (outer, then holes).
#[derive(Clone, Debug)]
pub struct NumberedRegion {
    /// The outer loop.
    pub outer: NumberedLoop,
    /// The holes.
    pub holes: Vec<NumberedLoop>,
}

/// `loops` numbered one after the other from 0, in the order given.
pub fn number_loops<'a>(loops: impl IntoIterator<Item = &'a Loop2>) -> Vec<NumberedLoop> {
    let mut base = 0;
    loops
        .into_iter()
        .map(|lp| {
            let numbered = NumberedLoop {
                lp: lp.clone(),
                from: (base..base + lp.segs.len()).map(|n| vec![n]).collect(),
            };
            base += lp.segs.len();
            numbered
        })
        .collect()
}

/// The corners of a rational piece's chords, or `None` for any other segment:
/// [`crate::rational_piece::chord_points`] or [`crate::rational_piece::even_chord_points`].
pub type Chords = fn(&Seg2) -> Option<Vec<Vec2>>;

/// `lp` with each rational piece as its `chords` ([`NumberedLoop::in_chords`]).
#[must_use]
pub fn in_chords(lp: &Loop2, chords: Chords) -> Loop2 {
    NumberedLoop {
        lp: lp.clone(),
        from: Vec::new(),
    }
    .in_chords(chords)
    .lp
}

/// `regions` numbered in profile order ([`profile_loops`]), as given (not yet oriented).
pub fn number_regions(regions: &[Region2]) -> Vec<NumberedRegion> {
    let mut loops = number_loops(profile_loops(regions)).into_iter();
    regions
        .iter()
        .filter_map(|r| {
            Some(NumberedRegion {
                outer: loops.next()?,
                holes: loops.by_ref().take(r.holes.len()).collect(),
            })
        })
        .collect()
}

impl NumberedLoop {
    /// The profile segments under segment `i`.
    pub fn numbers(&self, i: usize) -> &[usize] {
        self.from.get(i).map_or(&[], Vec::as_slice)
    }

    /// Run the other way round.
    #[must_use]
    pub fn reversed(&self) -> NumberedLoop {
        NumberedLoop {
            lp: self.lp.reversed(),
            from: self.from.iter().rev().cloned().collect(),
        }
    }

    /// Counter-clockwise (as [`Loop2::ccw`]); clockwise when `hole`. Every builder orients its
    /// loops this way, through [`NumberedRegion::oriented`] or this.
    #[must_use]
    pub fn oriented(&self, hole: bool) -> NumberedLoop {
        let ccw = if self.lp.is_ccw() {
            self.clone()
        } else {
            self.reversed()
        };
        if hole { ccw.reversed() } else { ccw }
    }

    /// Each segment replaced by `f` of it (the same segment, moved).
    #[must_use]
    pub fn map_segs(&self, f: impl Fn(&Seg2) -> Seg2) -> NumberedLoop {
        NumberedLoop {
            lp: Loop2 {
                segs: self.lp.segs.iter().map(f).collect(),
            },
            from: self.from.clone(),
        }
    }

    /// Each rational piece ([`Seg2::Rational`]) as the lines of its `chords`, each over what the
    /// piece ran over; every other segment as it is.
    #[must_use]
    pub fn in_chords(&self, chords: Chords) -> NumberedLoop {
        let mut out = NumberedLoop {
            lp: Loop2 { segs: Vec::new() },
            from: Vec::new(),
        };
        for (i, s) in self.lp.segs.iter().enumerate() {
            let Some(points) = chords(s) else {
                out.lp.segs.push(*s);
                out.from.push(self.numbers(i).to_vec());
                continue;
            };
            for (a, b) in points.iter().zip(points.iter().skip(1)) {
                out.lp.segs.push(Seg2::Line { a: *a, b: *b });
                out.from.push(self.numbers(i).to_vec());
            }
        }
        out
    }

    /// The closed loop with its ends put together: at each joint whose two ends are more than
    /// `open` apart, one of the two segments is moved so that they meet, the other end of it
    /// staying where it is ([`ending_at`]). A line or a free curve is moved before an arc is, and
    /// the segment after the joint before the one before it. A joint stays as it is where that
    /// would move a point of the segment further than `most`. The sketch takes ends a little apart
    /// as one corner, and a kernel wants them closer (#23836).
    #[must_use]
    pub fn end_to_end(&self, open: f64, most: f64) -> NumberedLoop {
        let mut segs = self.lp.segs.clone();
        let n = segs.len();
        for i in 0..n {
            let before = (i + n - 1) % n;
            let (Some(prev), Some(next)) = (segs.get(before).copied(), segs.get(i).copied()) else {
                continue;
            };
            let (end, start) = (prev.end(), next.start());
            let gap = end.dist(start);
            if before == i || gap.is_nan() || gap <= open {
                continue;
            }
            let after = || ending_at(&next, end, true, most).map(|s| (i, s));
            let ahead = || ending_at(&prev, start, false, most).map(|s| (before, s));
            let arc = |s: &Seg2| matches!(s, Seg2::Arc { .. });
            let moved = if arc(&next) && !arc(&prev) {
                ahead().or_else(after)
            } else {
                after().or_else(ahead)
            };
            if let Some((k, s)) = moved
                && let Some(slot) = segs.get_mut(k)
            {
                *slot = s;
            }
        }
        NumberedLoop {
            lp: Loop2 { segs },
            from: self.from.clone(),
        }
    }

    /// Start at segment `k`.
    pub fn rotate_left(&mut self, k: usize) {
        if k < self.lp.segs.len() && self.from.len() == self.lp.segs.len() {
            self.lp.segs.rotate_left(k);
            self.from.rotate_left(k);
        }
    }

    /// This loop (a full circle) re-split as `pieces` (arcs of the same circle): each piece runs
    /// over every arc of this loop it overlaps.
    #[must_use]
    pub fn resplit_circle(&self, pieces: Loop2) -> NumberedLoop {
        let from = arc_overlaps(&pieces.segs, &self.lp.segs)
            .into_iter()
            .map(|js| union(js.iter().map(|j| self.numbers(*j))))
            .collect();
        NumberedLoop { lp: pieces, from }
    }

    /// Re-split into exactly `n` segments, other loops split their longest segments in half. A
    /// full circle is split once round (one turn, every arc a positive sweep) to follow a lead
    /// loop: at the lead's vertex directions `angles` when they go round in order (counter-
    /// clockwise, or clockwise when `clockwise`), otherwise from the first of them at the lead's
    /// perimeter `fractions` (the share of the lead's length before each vertex; evenly when
    /// those are unusable).
    #[must_use]
    pub fn resample(
        &self,
        n: usize,
        angles: &[f64],
        fractions: &[f64],
        clockwise: bool,
    ) -> NumberedLoop {
        let lp = &self.lp;
        let circle = lp.segs.iter().all(|s| matches!(s, Seg2::Arc { .. }))
            && lp.segs.windows(2).all(|w| match (w.first(), w.get(1)) {
                (
                    Some(Seg2::Arc {
                        center: c1,
                        radius: r1,
                        ..
                    }),
                    Some(Seg2::Arc {
                        center: c2,
                        radius: r2,
                        ..
                    }),
                ) => c1.dist(*c2) < 1e-9 && (r1 - r2).abs() < 1e-9,
                _ => false,
            });
        if circle
            && n > 0
            && let Some(Seg2::Arc { center, radius, .. }) = lp.segs.first().copied()
        {
            let a = circle_breaks(n, angles, fractions, clockwise);
            let segs: Vec<Seg2> = (0..a.len())
                .filter_map(|i| {
                    let s = *a.get(i)?;
                    let e = if i + 1 < a.len() {
                        *a.get(i + 1)?
                    } else {
                        a.first()? + std::f64::consts::TAU
                    };
                    Some(Seg2::Arc {
                        center,
                        radius,
                        start: s,
                        sweep: e - s,
                    })
                })
                .collect();
            return self.resplit_circle(Loop2 { segs });
        }
        let mut out = self.clone();
        while out.lp.segs.len() < n {
            let Some((k, _)) = out
                .lp
                .segs
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.length().total_cmp(&b.1.length()))
            else {
                break;
            };
            out.split_half(k);
        }
        out
    }

    /// The loop as matched for a loft (`solidcore_ops::sweep::match_loft_sections`): `segs`, each
    /// over the numbers of the segments of this loop `from` names.
    #[must_use]
    pub fn matched(&self, segs: Vec<Seg2>, from: &[Vec<usize>]) -> NumberedLoop {
        let from = from
            .iter()
            .map(|ix| {
                if let [i] = ix.as_slice() {
                    self.numbers(*i).to_vec()
                } else {
                    union(ix.iter().map(|i| self.numbers(*i)))
                }
            })
            .collect();
        NumberedLoop {
            lp: Loop2 { segs },
            from,
        }
    }

    /// Each run of lines that `joins` says continue one another as a single line, over what
    /// they all ran over. (Adjacent profiles merged into one region keep a vertex where each
    /// shared edge met the outline.)
    #[must_use]
    pub fn merged_lines(&self, joins: impl Fn(&Seg2, &Seg2) -> bool) -> NumberedLoop {
        let n = self.lp.segs.len();
        let join = |i: usize, j: usize| match (self.lp.segs.get(i), self.lp.segs.get(j)) {
            (Some(s @ Seg2::Line { .. }), Some(t @ Seg2::Line { .. })) => joins(s, t),
            _ => false,
        };
        // Start where a run starts (a loop of nothing but one run stays as it is).
        let Some(k) = (0..n).find(|&i| !join((i + n - 1) % n, i)) else {
            return self.clone();
        };
        let mut out = NumberedLoop {
            lp: Loop2 { segs: Vec::new() },
            from: Vec::new(),
        };
        for j in 0..n {
            let i = (k + j) % n;
            let (Some(s), from) = (self.lp.segs.get(i).copied(), self.numbers(i)) else {
                continue;
            };
            if j > 0
                && join((i + n - 1) % n, i)
                && let (Some(Seg2::Line { b, .. }), Some(prev)) =
                    (out.lp.segs.last_mut(), out.from.last_mut())
            {
                *b = s.end();
                *prev = union([prev.as_slice(), from]);
                continue;
            }
            out.lp.segs.push(s);
            out.from.push(from.to_vec());
        }
        out
    }

    /// The same loop started at a segment `joins` does not join to the one before it, so no run of
    /// joined segments wraps round the loop's end (as it is when every segment joins the next).
    #[must_use]
    pub fn starting_a_run(&self, joins: impl Fn(&Seg2, &Seg2) -> bool) -> NumberedLoop {
        let mut out = self.clone();
        if let Some(k) = self.run_start(joins) {
            out.rotate_left(k);
        }
        out
    }

    /// The first segment `joins` does not join to the one before it, where
    /// [`NumberedLoop::starting_a_run`] starts the loop (none when every segment joins the next).
    pub fn run_start(&self, joins: impl Fn(&Seg2, &Seg2) -> bool) -> Option<usize> {
        let segs = &self.lp.segs;
        let n = segs.len();
        let joined = |i: usize| matches!((segs.get((i + n - 1) % n), segs.get(i)), (Some(s), Some(t)) if joins(s, t));
        (0..n).find(|&i| !joined(i))
    }

    /// Split segment `k` in half, both halves over what it ran over.
    fn split_half(&mut self, k: usize) {
        if k >= self.lp.segs.len() || k >= self.from.len() {
            return;
        }
        let s = self.lp.segs.remove(k);
        let (p, q) = s.split_half();
        self.lp.segs.insert(k, q);
        self.lp.segs.insert(k, p);
        let from = self.from.get(k).cloned().unwrap_or_default();
        self.from.insert(k, from);
    }
}

impl NumberedRegion {
    /// The region as the builders build it: outer loop counter-clockwise, holes clockwise.
    #[must_use]
    pub fn oriented(&self) -> NumberedRegion {
        NumberedRegion {
            outer: self.outer.oriented(false),
            holes: self.holes.iter().map(|h| h.oriented(true)).collect(),
        }
    }

    /// Each loop replaced by `f` of it.
    #[must_use]
    pub fn map_loops(&self, f: impl Fn(&NumberedLoop) -> NumberedLoop) -> NumberedRegion {
        NumberedRegion {
            outer: f(&self.outer),
            holes: self.holes.iter().map(f).collect(),
        }
    }

    /// The outer loop, then the holes.
    pub fn loops(&self) -> impl Iterator<Item = &NumberedLoop> {
        std::iter::once(&self.outer).chain(&self.holes)
    }

    /// For each segment of `joined` (this region with runs of its segments joined into one, the
    /// same way round), the first of this region's segments that it stands for: the one that
    /// follows a segment outside the run.
    #[must_use]
    pub fn firsts(&self, joined: &NumberedRegion) -> Vec<Option<Seg2>> {
        // Each segment by its number, with the number of the segment before it.
        let mut drawn = std::collections::HashMap::new();
        for l in self.loops() {
            let mut before = l.from.last().and_then(|from| from.first());
            for (s, from) in l.lp.segs.iter().zip(&l.from) {
                let Some(n) = from.first() else { continue };
                drawn.insert(*n, (*s, before));
                before = Some(n);
            }
        }
        let first = |run: &Vec<usize>| {
            let starts = |n: &&usize| {
                drawn
                    .get(*n)
                    .is_some_and(|(_, before)| before.is_none_or(|b| !run.contains(b)))
            };
            let n = run.iter().find(starts).or_else(|| run.first())?;
            drawn.get(n).map(|(s, _)| *s)
        };
        joined.loops().flat_map(|l| &l.from).map(first).collect()
    }

    /// The region's geometry.
    pub fn region(&self) -> Region2 {
        Region2 {
            outer: self.outer.lp.clone(),
            holes: self.holes.iter().map(|h| h.lp.clone()).collect(),
        }
    }
}

/// `s` with its start (`first`) or its end moved to `p`, its other end where it is: a line's or a
/// free curve's end point, and an arc turned and scaled about its other end, so that it stays an
/// arc of the same angle. `None` where that moves a point of it further than `most` (the far side
/// of an arc of nearly a full turn), or turns it round.
fn ending_at(s: &Seg2, p: Vec2, first: bool, most: f64) -> Option<Seg2> {
    let (from, held) = if first {
        (s.start(), s.end())
    } else {
        (s.end(), s.start())
    };
    let gap = from.dist(p);
    if gap.is_nan() || gap > most {
        return None;
    }
    let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *s
    else {
        return Some(crate::sketch::seg_with_end_at(s, p, first));
    };
    let (old, new) = (from - held, p - held);
    let chord = old.len();
    // A point moves its distance from the held end times the gap over the chord. The farthest is
    // the moved end up to half a turn, then the point across the circle.
    let far = if sweep.abs() <= std::f64::consts::PI {
        chord
    } else {
        2.0 * radius
    };
    let along = old.dot(new);
    if !(chord > 0.0 && along > 0.0 && far * gap <= most * chord) {
        return None;
    }
    // The turn and scale that take `old` to `new`, as a complex number.
    let (re, im) = (along / (chord * chord), old.cross(new) / (chord * chord));
    let arm = center - held;
    Some(Seg2::Arc {
        center: held + Vec2::new(arm.x * re - arm.y * im, arm.x * im + arm.y * re),
        radius: radius * crate::det::hypot(re, im),
        start: start + crate::det::atan2(im, re),
        sweep,
    })
}

/// The smallest arc a circle is split into (radians).
const MIN_SWEEP: f64 = 1e-9;

/// `n` increasing break angles of one turn round a circle (each step and the closing step back
/// to the first, one turn on, positive) for a circle following a lead loop: `angles` (the lead's
/// vertex directions) when they go round once in order in the lead's direction (counter-clockwise,
/// or clockwise when `clockwise`), otherwise from the first of them at the lead's perimeter
/// `fractions`, or evenly. A non-star-shaped lead's directions turn back on themselves: forcing
/// them to increase wound the circle round many times (#2570).
fn circle_breaks(n: usize, angles: &[f64], fractions: &[f64], clockwise: bool) -> Vec<f64> {
    use std::f64::consts::TAU;
    let sign = if clockwise { -1.0 } else { 1.0 };
    // Angles measured in the lead's direction of travel.
    let along: Vec<f64> = angles.iter().map(|a| sign * a).collect();
    let run = (along.len() == n)
        .then(|| one_turn(&along))
        .flatten()
        .unwrap_or_else(|| {
            let start = along
                .first()
                .copied()
                .filter(|a| a.is_finite())
                .unwrap_or(0.0);
            let even = || (0..n).map(|i| i as f64 / n as f64).collect::<Vec<f64>>();
            let f = if usable_fractions(n, fractions) {
                fractions.to_vec()
            } else {
                even()
            };
            f.iter().map(|f| start + TAU * f).collect()
        });
    let mut breaks: Vec<f64> = run.into_iter().map(|a| sign * a).collect();
    if clockwise {
        breaks.reverse();
    }
    breaks
}

/// `along` unwrapped into one increasing turn (each step the shortest positive one), or `None`
/// when they do not go round once in order.
fn one_turn(along: &[f64]) -> Option<Vec<f64>> {
    let mut out: Vec<f64> = Vec::with_capacity(along.len());
    for &x in along {
        if !x.is_finite() {
            return None;
        }
        let next = match out.last() {
            Some(&prev) => {
                let step = (x - prev).rem_euclid(std::f64::consts::TAU);
                if step <= MIN_SWEEP {
                    return None;
                }
                prev + step
            }
            None => x,
        };
        out.push(next);
    }
    let (first, last) = (*out.first()?, *out.last()?);
    (last - first < std::f64::consts::TAU - MIN_SWEEP).then_some(out)
}

/// `fractions` are `n` finite, strictly increasing shares of a turn from 0, all under one.
fn usable_fractions(n: usize, fractions: &[f64]) -> bool {
    fractions.len() == n
        && fractions.first().is_some_and(|f| f.abs() < MIN_SWEEP)
        && fractions
            .windows(2)
            .all(|w| matches!(w, [a, b] if b - a > MIN_SWEEP))
        && fractions
            .last()
            .is_some_and(|f| f.is_finite() && *f < 1.0 - MIN_SWEEP)
}

/// Every number of `sets`, once each, in order.
fn union<'a>(sets: impl IntoIterator<Item = &'a [usize]>) -> Vec<usize> {
    sets.into_iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .collect()
}

/// Which arcs of `originals` (arcs of one circle) each arc of `pieces` (arcs of the same
/// circle) runs over: a circle re-split at other angles comes from every original arc it
/// overlaps.
fn arc_overlaps(pieces: &[Seg2], originals: &[Seg2]) -> Vec<Vec<usize>> {
    use std::f64::consts::TAU;
    // An arc as its counter-clockwise start angle and (positive) sweep.
    let span = |s: &Seg2| match *s {
        Seg2::Arc { start, sweep, .. } => Some(if sweep < 0.0 {
            (start + sweep, -sweep)
        } else {
            (start, sweep)
        }),
        _ => None,
    };
    let eps = 1e-9;
    pieces
        .iter()
        .map(|p| {
            let Some((p0, pw)) = span(p) else {
                return Vec::new();
            };
            (0..originals.len())
                .filter(|&j| {
                    originals.get(j).and_then(span).is_some_and(|(o0, ow)| {
                        // The original's start, seen from the piece's start going round.
                        let d = (o0 - p0).rem_euclid(TAU);
                        d < pw - eps || d + ow > TAU + eps || ow >= TAU - eps
                    })
                })
                .collect()
        })
        .collect()
}

/// `t` carries on from `s` in the same straight line: the turn at their meeting point is within
/// rounding of none, measured against both lengths.
pub fn continues_straight(s: &Seg2, t: &Seg2) -> bool {
    let (u, v) = (s.end() - s.start(), t.end() - t.start());
    let (lu, lv) = (u.len(), v.len());
    lu > 0.0
        && lv > 0.0
        && s.end().dist(t.start()) <= 1e-9 * (lu + lv)
        && u.dot(v) > 0.0
        && u.cross(v).abs() <= 1e-9 * lu * lv
}

/// Whether the drawn line `a`→`b` is taken as one of the lines merged into the straight segment
/// `c`→`d` (the chord). `true` when the chord has a length and each of `a` and `b` lies off the
/// line through `c` and `d` by no more than `turn` times the distance, measured along the chord,
/// from that point's foot on the chord to the chord's nearer end (nothing where the foot falls
/// outside the chord), plus a rounding allowance: 1e-10 times the square of the longest of the
/// chord, the line and 1, over the chord's length. `false` for a chord of no length.
pub fn merged_into_chord(a: Vec2, b: Vec2, c: Vec2, d: Vec2, turn: f64) -> bool {
    let chord = d - c;
    let l2 = chord.len2();
    if l2.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return false;
    }
    let scale = chord.len().max((b - a).len()).max(1.0);
    let near = |p: Vec2| {
        // `along` and the cross product: the distance along the chord and the distance off its
        // line, each times the chord's length.
        let along = (p - c).dot(chord);
        let reach = along.min(l2 - along).max(0.0);
        chord.cross(p - c).abs() <= turn * reach + 1e-10 * scale * scale
    };
    near(a) && near(b)
}

/// `t` carries on from `s` without a corner: it starts where `s` ends and runs the same way there,
/// within a millionth of a radian.
pub fn continues_smoothly(s: &Seg2, t: &Seg2) -> bool {
    let (u, v) = (
        crate::sketch::seg_end_tangent(s),
        crate::sketch::seg_start_tangent(t),
    );
    let (lu, lv) = (u.len(), v.len());
    lu > 0.0
        && lv > 0.0
        && s.end().dist(t.start()) <= 1e-9 * (1.0 + t.start().len())
        && u.dot(v) > 0.0
        && u.cross(v).abs() <= 1e-6 * lu * lv
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #23836: arcs, a line and a cubic that miss each other by a hair are put end to end: the
    /// line or the cubic moves its end, and of two arcs the later is turned and scaled about its
    /// other end, keeping its angle. A gap within `open` and the numbers stay as they are, and so
    /// does the joint of an arc of nearly a full turn, whose far side would move too far.
    #[test]
    fn segments_that_miss_by_a_hair_are_put_end_to_end() {
        use std::f64::consts::PI;
        let v = Vec2::new;
        let arc = |center: Vec2, start: f64, sweep: f64| Seg2::Arc {
            center,
            radius: 5.0,
            start,
            sweep,
        };
        let e = 1e-4;
        let off = v(20.0 + 0.6 * e, 0.8 * e);
        let segs = vec![
            Seg2::Line {
                a: v(0.0, -5.0),
                b: v(20.0, -5.0 + e),
            },
            arc(v(20.0, 0.0), -PI / 2.0, PI / 2.0),
            arc(off, 0.0, PI / 2.0),
            Seg2::Cubic {
                p0: v(20.0, 5.0),
                p1: v(13.0, 6.0),
                p2: v(7.0, 6.0),
                p3: v(0.0, 5.0),
            },
            arc(v(0.0, 1e-9), PI / 2.0, PI),
        ];
        let drawn = number_loops([&Loop2 { segs: segs.clone() }]).remove(0);
        let joined = drawn.end_to_end(1e-6, 1e-3);
        assert_eq!(joined.from, drawn.from);
        let s = &joined.lp.segs;
        let gap = |i: usize| s[(i + 4) % 5].end().dist(s[i].start());
        for i in 1..4 {
            assert!(gap(i) < 1e-13, "joint {i}: {}", gap(i));
        }
        assert_eq!((s[1], s[4]), (segs[1], segs[4]), "neither arc need move");
        assert!(s[2].end().dist(segs[2].end()) < 1e-13);
        let Seg2::Arc { radius, sweep, .. } = s[2] else {
            panic!("{:?}", s[2]);
        };
        assert!(sweep == PI / 2.0 && (radius - 5.0).abs() < e);
        assert!(gap(4) > 0.0 && gap(0) > 0.0, "within `open`");

        // Two arcs of nearly a full turn, each with its ends 0.01 apart.
        let wide = |c: f64, start: f64| arc(v(c, 0.0), start + 1e-3, 2.0 * PI - 2e-3);
        let pair = number_loops([&Loop2 {
            segs: vec![wide(-5.0, 0.0), wide(5.0 + e, PI)],
        }])
        .remove(0);
        assert_eq!(pair.end_to_end(1e-6, 1e-3).lp, pair.lp);
    }

    /// #23836: a line of 3e-5 whose start is moved to 1.9e-5 along it, joined with the long line
    /// after it, still stands for the short one first, though the long one starts nearer; also
    /// with the loop starting inside the run, and run the other way, where the long one is first.
    #[test]
    fn a_joined_line_stands_for_its_first_line_wherever_its_start_was_moved() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let short = line(v(0.0, 0.0), v(3e-5, 0.0));
        let long = line(v(3e-5, 0.0), v(10.0, 0.0));
        let rest = [
            line(v(10.0, 0.0), v(10.0, 5.0)),
            line(v(10.0, 5.0), v(1.9e-5, 0.0)),
        ];
        for segs in [
            vec![short, long, rest[0], rest[1]],
            vec![long, rest[0], rest[1], short],
        ] {
            let outer = number_loops([&Loop2 { segs }]).remove(0);
            for (outer, first) in [(outer.clone(), short), (outer.reversed(), long.reversed())] {
                let drawn = NumberedRegion {
                    outer,
                    holes: vec![],
                };
                let joined =
                    drawn.map_loops(|l| l.end_to_end(1e-6, 1e-3).merged_lines(continues_straight));
                let firsts = drawn.firsts(&joined);
                assert_eq!(firsts.len(), 3);
                let k = joined.outer.from.iter().position(|f| f.len() == 2).unwrap();
                assert_eq!(firsts[k], Some(first));
            }
        }
    }

    /// A cubic arriving at (3, 0) along (1, 1), and three that start there: along (2, 2), the same
    /// way; along (1, 0.9), a corner; and along (-1, -1), back the way it came. One starting 0.1
    /// away does not carry on, whichever way it runs.
    #[test]
    fn a_cubic_carries_on_smoothly_only_the_way_the_last_one_ran() {
        let v = Vec2::new;
        let from = |a: Vec2, d: Vec2| Seg2::Cubic {
            p0: a,
            p1: a + d,
            p2: a + d * 2.0,
            p3: a + v(5.0, 0.0),
        };
        let s = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(1.0, -1.0),
            p2: v(2.0, -1.0),
            p3: v(3.0, 0.0),
        };
        let end = v(3.0, 0.0);
        assert!(continues_smoothly(&s, &from(end, v(2.0, 2.0))));
        assert!(!continues_smoothly(&s, &from(end, v(1.0, 0.9))));
        assert!(!continues_smoothly(&s, &from(end, v(-1.0, -1.0))));
        assert!(!continues_smoothly(&s, &from(v(3.1, 0.0), v(1.0, 1.0))));
    }

    /// A loop of a line and a rational piece in chords: the line as it was, every chord numbered
    /// as the piece, one after the other round the same corners.
    #[test]
    fn a_loop_in_chords_numbers_each_chord_as_its_piece() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
        let corners = [(10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)];
        for (i, (x, y)) in corners.into_iter().enumerate() {
            p[i] = Vec2::new(x, y);
            w[i] = [1.0, 2.0, 2.0, 1.0][i];
        }
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(10.0, 0.0),
        };
        let lp = NumberedLoop {
            lp: Loop2 {
                segs: vec![line, Seg2::Rational { n: 3, p, w }],
            },
            from: vec![vec![4], vec![5]],
        };
        let out = lp.in_chords(crate::rational_piece::even_chord_points);
        let segs = &out.lp.segs;
        assert_eq!((segs.len(), segs[0]), (25, line));
        assert_eq!(out.numbers(0), &[4]);
        assert!((1..25).all(|i| out.numbers(i) == [5]));
        assert!(segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
        assert!(segs.windows(2).all(|e| e[0].end() == e[1].start()));
        assert_eq!(segs[24].end(), Vec2::ZERO);
    }

    /// #23836 with #34064: where a rational piece starts a hair from the line before it, its first
    /// control point goes to the line's end, its weights and the other points as they were. Its
    /// chords taken after that start and end on the line, and none of their corners moves further
    /// than the gap. In chords first, the chord at the gap would close it alone.
    #[test]
    fn a_rational_piece_is_put_end_to_end_before_it_is_taken_in_chords() {
        let e = 9e-5;
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
        for (i, (x, y)) in [(10.0, e), (10.0, 10.0), (0.0, 10.0), (0.0, e)]
            .into_iter()
            .enumerate()
        {
            p[i] = Vec2::new(x, y);
            w[i] = [1.0, 2.0, 2.0, 1.0][i];
        }
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(10.0, 0.0),
        };
        let drawn = number_loops([&Loop2 {
            segs: vec![line, Seg2::Rational { n: 3, p, w }],
        }])
        .remove(0);
        let even = crate::rational_piece::even_chord_points;
        let met = drawn.end_to_end(1e-6, 1e-3);
        let segs = &met.lp.segs;
        for i in 0..2 {
            assert_eq!(segs[i].end(), segs[1 - i].start());
        }
        let Seg2::Rational { n: 3, p: q, w: v } = segs[1] else {
            panic!("{:?}", segs[1]);
        };
        assert_eq!((q[1], q[2], v), (p[1], p[2], w));
        assert_eq!(met.from, drawn.from);

        let (chords, apart) = (met.in_chords(even), drawn.in_chords(even));
        let (chords, apart) = (&chords.lp.segs, &apart.lp.segs);
        assert_eq!((chords.len(), apart.len()), (25, 25));
        let next = chords.iter().cycle().skip(1);
        for (i, ((c, next), apart)) in chords.iter().zip(next).zip(apart).enumerate() {
            assert_eq!(c.end(), next.start(), "{i}");
            assert!(c.end().dist(apart.end()) <= e * (1.0 + 1e-9), "{i}");
        }
        // The corner next to the end goes most of the way with it.
        assert!(chords[1].end().dist(apart[1].end()) > 0.5 * e);
    }

    #[test]
    fn a_line_merged_into_a_chord_is_told_from_a_line_beside_it() {
        // Two lines and the chord between their far ends; `middle` lies about 3.8e-8 off the chord.
        let (right, middle, left) = (
            Vec2::new(45., -43.94999999955),
            Vec2::new(-2.8e-10, -43.949999961),
            Vec2::new(-45., -43.9499999989),
        );
        assert!(merged_into_chord(right, middle, right, left, 1e-6));
        assert!(merged_into_chord(left, middle, left, right, 1e-6));
        // A line 5e-5 beside the chord (0,0)-(100,0), from 10 to 90 along it.
        let (c, d) = (Vec2::new(0., 0.), Vec2::new(100., 0.));
        assert!(!merged_into_chord(
            Vec2::new(10., -0.00005),
            Vec2::new(90., -0.00005),
            c,
            d,
            1e-6
        ));
        // A line from the chord's start to a point 50 along it: 4e-5 off passes, 6e-5 off does not.
        assert!(merged_into_chord(c, Vec2::new(50., 0.00004), c, d, 1e-6));
        assert!(!merged_into_chord(c, Vec2::new(50., 0.00006), c, d, 1e-6));
        assert!(!merged_into_chord(c, d, c, c, 1e-6));
    }
}
