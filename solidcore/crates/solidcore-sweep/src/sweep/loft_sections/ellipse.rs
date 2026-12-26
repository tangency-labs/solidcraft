//! A full ellipse as a loft section: whether the walls from an outline of corners to it cross, and
//! the pairing by the outline's convex hull that keeps them apart.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust                      | Upstream |
//! |---------------------------|----------|
//! | [`Ellipse`]               | (none)   |
//! | [`hull_connectors`]       | (none)   |
//!
//! **An ellipse is a circle seen aslant.** Two walls between parallel planes cross where some
//! `(1 - v) A + v B` has one point twice, and a linear map of the planes takes such a point to such
//! a point. So the plane is shrunk along the ellipse's long axis until the ellipse is a circle of
//! its smaller half axis, and the walls are judged there as a circle's ([`super::crossing`]). A
//! shrinking map moves no two points apart, so what is proved further apart than a bound there is
//! further apart here too.
//!
//! **Its parameter.** A piece of an ellipse is the slanted image of an arc, rational quadratic too,
//! so its parameter gives the angle as an arc's does. An ellipse comes as four quarters, one drawn
//! curve: a wall whose run goes over the end of a quarter has its pieces joined, and the skin's
//! parameter there is only bounded (`JOINED_SHARE` in [`super::crossing`]).
//!
//! **The pairing.** A corner on the outline's hull is joined to the point of the ellipse that lies
//! from the ellipse's centre as the corner lies from the outline's centroid, and the corners of a
//! pocket share the ellipse's angle between by length, as on a circle ([`super::hull_turn`]). The
//! pairs are given to the matching as connectors, which then cuts the sections as it always does.

use super::{
    angle, centroid, cross2, crossing, det, dist, dot, hull_turn, length, one_turn, SectionPoint,
    Seg2, Traced, Vec2, Wound, MIN_EDGE,
};
use std::f64::consts::TAU;

/// The runs of an ellipse a loft matched: where each starts, how far it goes round, and whether it
/// goes on the one before it.
type Runs = Vec<(f64, f64, bool)>;

/// A full ellipse: the point at the angle `t` is `centre + u cos t + v sin t` (`u` and `v` two
/// conjugate half diameters, `v` a quarter turn on from `u`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Ellipse {
    centre: Vec2,
    u: Vec2,
    v: Vec2,
}

impl Ellipse {
    /// The ellipse whose pieces, once round it, `segs` are; `None` for any other loop. Every
    /// piece's ends and apex lie within [`MIN_EDGE`] of where the first piece's ellipse has them.
    pub(super) fn of(segs: &[Seg2]) -> Option<Ellipse> {
        let Seg2::Conic { a, apex, b, w } = *segs.first()? else {
            return None;
        };
        // An arc's apex and the middle of its chord lie 1 / cos h and cos h from the centre, h half
        // its sweep and cos h its weight; an ellipse's piece is such an arc under a linear map.
        if !(w > 0.0 && w < 1.0) {
            return None;
        }
        let centre = apex + ((a + b) * 0.5 - apex) * (1.0 / (1.0 - w * w));
        let sweep = 2.0 * det::acos(w);
        let u = a - centre;
        let v = (b - centre - u * det::cos(sweep)) * (1.0 / det::sin(sweep));
        let whole = Ellipse { centre, u, v };
        let area = cross2(u, v);
        if !(area.is_finite() && area != 0.0) {
            return None;
        }
        let mut at = 0.0;
        for s in segs {
            let Seg2::Conic { a, apex, b, w } = *s else {
                return None;
            };
            if !(w > 0.0 && w < 1.0) {
                return None;
            }
            let half = det::acos(w);
            // All one way round: `v` is a quarter turn on the way the first piece goes.
            let middle = centre + (whole.at(at + half) - centre) * (1.0 / w);
            let next = at + 2.0 * half;
            if dist(a, whole.at(at)) > MIN_EDGE
                || dist(apex, middle) > MIN_EDGE
                || dist(b, whole.at(next)) > MIN_EDGE
            {
                return None;
            }
            at = next;
        }
        ((at - TAU).abs() < 1e-6).then_some(whole)
    }

    fn at(&self, t: f64) -> Vec2 {
        self.centre + self.u * det::cos(t) + self.v * det::sin(t)
    }

    /// `d`, a direction from the centre, on the circle of radius one the ellipse is the image of.
    fn on_circle(&self, d: Vec2) -> Vec2 {
        let area = cross2(self.u, self.v);
        Vec2::new(cross2(d, self.v) / area, cross2(self.u, d) / area)
    }

    /// The angle at which the ellipse has the point in the direction `d` from its centre.
    fn angle_towards(&self, d: Vec2) -> f64 {
        angle(self.on_circle(d))
    }

    /// The smaller half axis: the least length the map from the circle of radius one gives.
    fn smaller_axis(&self) -> f64 {
        let area = cross2(self.u, self.v).abs();
        let sum = dot(self.u, self.u) + dot(self.v, self.v);
        let larger = (0.5 * (sum + (sum * sum - 4.0 * area * area).max(0.0).sqrt())).sqrt();
        area / larger
    }

    /// How the runs from the corners of an outline to the arcs `runs` (each its start and signed
    /// sweep as angles of this ellipse, and whether it is joined of several pieces) are judged
    /// ([`crossing::walls_cross`]). `outline` are the outline's pieces, one to a run, and `axes` its
    /// plane's axes in the ellipse's plane.
    fn judged(
        &self,
        outline: &[Seg2],
        about: Vec2,
        axes: [Vec2; 2],
        runs: &[(f64, f64, bool)],
    ) -> crossing::Walls {
        let radius = self.smaller_axis();
        let arcs: Vec<Seg2> = runs
            .iter()
            .map(|&(start, sweep, _)| Seg2::Arc {
                center: Vec2::new(0.0, 0.0),
                radius,
                start,
                sweep,
            })
            .collect();
        let joined: Vec<bool> = runs.iter().map(|r| r.2).collect();
        let shrunk = axes.map(|d| self.on_circle(d) * radius);
        crossing::walls_cross(outline, about, shrunk, &arcs, &joined)
    }

    /// How the walls from the matched outline `a` to the matched pieces `b` of this ellipse are
    /// judged, `joins` saying which segments go on the run of the one before.
    /// [`crossing::Walls::Unsure`] where a run of the outline is not one line or one arc.
    pub(super) fn matched(
        &self,
        a: &Traced,
        axes: [Vec2; 2],
        b: &Traced,
        joins: &[bool],
    ) -> crossing::Walls {
        let whole = |a: &Traced| -> Option<(Vec<Seg2>, Runs)> {
            let n = a.segs.len();
            let mut starts: Vec<usize> = (0..n)
                .filter(|&i| i == 0 || !joins.get(i).copied().unwrap_or(false))
                .collect();
            starts.push(n);
            let (mut outline, mut runs) = (Vec::new(), Vec::new());
            for w in starts.windows(2) {
                let (&i, &j) = (w.first()?, w.get(1)?);
                let last = j.checked_sub(1)?;
                let joined = last > i;
                outline.push(match (*a.segs.get(i)?, *a.segs.get(last)?) {
                    (first, _) if !joined => first,
                    // The cuts of one line, or of one arc: from one corner to the next.
                    (Seg2::Line { a: from, .. }, Seg2::Line { b: to, .. }) => {
                        Seg2::Line { a: from, b: to }
                    }
                    (
                        Seg2::Arc {
                            center,
                            radius,
                            start,
                            ..
                        },
                        Seg2::Arc { .. },
                    ) => {
                        let mut sweep = 0.0;
                        for s in a.segs.get(i..j)? {
                            let Seg2::Arc { sweep: part, .. } = *s else {
                                return None;
                            };
                            sweep += part;
                        }
                        Seg2::Arc {
                            center,
                            radius,
                            start,
                            sweep,
                        }
                    }
                    _ => return None,
                });
                let mut sweep = 0.0;
                let mut start = None;
                for s in b.segs.get(i..j)? {
                    let from = self.angle_towards(s.start() - self.centre);
                    let to = self.angle_towards(s.end() - self.centre);
                    start.get_or_insert(from);
                    // (each piece is at most a quarter turn, either way round)
                    let part = (to - from).rem_euclid(TAU);
                    sweep += if part > 0.5 * TAU { part - TAU } else { part };
                }
                runs.push((start?, sweep, joined));
            }
            Some((outline, runs))
        };
        match whole(a) {
            Some((outline, runs)) => self.judged(&outline, centroid(&a.segs), axes, &runs),
            None => crossing::Walls::Unsure,
        }
    }

    /// Where the given pieces `segs` of this ellipse have its angle `t`.
    fn place(&self, segs: &[Seg2], t: f64) -> Option<SectionPoint> {
        for (piece, s) in segs.iter().enumerate() {
            let Seg2::Conic { a, b, w, .. } = *s else {
                return None;
            };
            let half = det::acos(w);
            let from = self.angle_towards(a - self.centre);
            let forward = (self.angle_towards(b - self.centre) - from).rem_euclid(TAU) < 0.5 * TAU;
            let gone = if forward { t - from } else { from - t }.rem_euclid(TAU);
            if gone > 2.0 * half {
                continue;
            }
            // The angle gone at the parameter p is 2 arg((1 - p) + p e^(ih)): solved for p.
            let (done, left) = (det::sin(0.5 * gone), det::sin(half - 0.5 * gone));
            let fraction = (done / (done + left)).clamp(0.0, 1.0);
            return Some(SectionPoint { piece, fraction });
        }
        // Between the last piece's end and the first's start, by rounding.
        Some(SectionPoint {
            piece: 0,
            fraction: 0.0,
        })
    }
}

/// The pairs that join the corners of the outline `given.0`, wound as `outline`, to the ellipse
/// `given.1`, wound as `round`, by the outline's hull (see the module notes; by the corners'
/// directions where they go round once in order), each the outline's point and the ellipse's.
/// `None` where that pairing cannot be made, or its walls are not proved apart.
pub(super) fn hull_connectors(
    ellipse: &Ellipse,
    given: (&[Seg2], &[Seg2]),
    (outline, round): (&Wound, &Wound),
) -> Option<Vec<[SectionPoint; 2]>> {
    let segs = &outline.l.segs;
    let about = centroid(segs);
    let carried = |d: Vec2| round.frame.undir(outline.frame.dir(d));
    let corners: Vec<Vec2> = segs.iter().map(|s| carried(s.start() - about)).collect();
    // Along the outline's travel: `u` to `v` may go the other way round.
    let normal = cross2(ellipse.u, ellipse.v);
    let sign = if (normal < 0.0) == round.back {
        1.0
    } else {
        -1.0
    };
    let along: Vec<f64> = corners
        .iter()
        .map(|d| sign * ellipse.angle_towards(*d))
        .collect();
    let total: f64 = segs.iter().map(length).sum();
    let shares: Vec<f64> = segs
        .iter()
        .scan(0.0, |before, s| {
            let share = *before / total;
            *before += length(s);
            Some(share)
        })
        .collect();
    let turn = one_turn(&along).or_else(|| hull_turn(&corners, &along, &shares))?;
    // The ends of the ellipse's own pieces, along the travel: a run over one is joined.
    let ends: Vec<f64> = given
        .1
        .iter()
        .map(|s| sign * ellipse.angle_towards(s.start() - ellipse.centre))
        .collect();
    let mut runs = Vec::new();
    for (i, &from) in turn.iter().enumerate() {
        let to = match turn.get(i + 1) {
            Some(&next) => next,
            None => turn.first()? + TAU,
        };
        let sweep = to - from;
        let joined = ends.iter().any(|e| {
            let on = (e - from).rem_euclid(TAU);
            on > 0.0 && on < sweep
        });
        runs.push((sign * from, sign * sweep, joined));
    }
    let axes = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)].map(carried);
    if ellipse.judged(segs, about, axes, &runs) != crossing::Walls::Apart {
        return None;
    }
    let mut pairs = Vec::new();
    for ((&t, seg), from) in turn.iter().zip(segs).zip(&outline.l.from) {
        // The corner on the outline as given: an end of the piece the segment came from.
        let corner = seg.start();
        let &piece = from.first()?;
        let s = given.0.get(piece)?;
        let fraction = if dist(s.start(), corner) <= dist(s.end(), corner) {
            0.0
        } else {
            1.0
        };
        let here = SectionPoint { piece, fraction };
        pairs.push([here, ellipse.place(given.1, sign * t)?]);
    }
    Some(pairs)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::{from_angle, len};
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    /// The ellipse about `centre` with the half axes `u` and `v`, as four quarters.
    fn quarters(centre: Vec2, u: Vec2, v: Vec2) -> Vec<Seg2> {
        let ends = [u, v, u * -1.0, v * -1.0];
        (0..4)
            .map(|k| {
                let (a, b) = (ends[k], ends[(k + 1) % 4]);
                Seg2::Conic {
                    a: centre + a,
                    apex: centre + a + b,
                    b: centre + b,
                    w: 0.5f64.sqrt(),
                }
            })
            .collect()
    }

    /// Four quarters are read as the ellipse they are, either way round, its smaller half axis
    /// too; a quarter short of the turn, or one off the ellipse, is none. A place on it is found
    /// again on its piece.
    #[test]
    fn an_ellipse_is_read_from_its_quarters() {
        let centre = Vec2::new(3.0, -4.0);
        let (u, v) = (from_angle(0.3) * 12.0, from_angle(0.3 + FRAC_PI_2) * 2.0);
        for (u, v) in [(u, v), (v, u)] {
            let segs = quarters(centre, u, v);
            let e = Ellipse::of(&segs).unwrap();
            assert!(len(e.centre - centre) < 1e-12);
            assert!((e.smaller_axis() - 2.0).abs() < 1e-12);
            for k in 0..40 {
                let t = f64::from(k) * TAU / 40.0 + 0.01;
                let p = e.place(&segs, t).unwrap();
                let on = segs[p.piece].point_at(p.fraction);
                assert!(dist(on, e.at(t)) < 1e-9, "{t}: {p:?}");
            }
            assert!(Ellipse::of(&segs[..3]).is_none());
            let mut off = segs.clone();
            off[2] = quarters(centre, u, v * 1.01)[2];
            assert!(Ellipse::of(&off).is_none());
        }
    }
}
