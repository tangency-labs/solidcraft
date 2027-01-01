//! Maths on the line beside a joint along which a part is asked where it lies: on a flat face beside
//! a straight joint, or a circle round a joint on a flat face or on the round wall standing on it.
//! Where an edge lying in the face crosses that line, an opening in the part may start or end; the
//! pieces between such places, and the ones held put together again. Points are `[x, y, z]`.
//!
//! And on how far out from the joint a face reaches ([`ledge`], [`falls_to_end`]), and on where lines
//! drawn on a flat or a round skin cross ([`Skin`], [`crossed`]).

use std::f64::consts::TAU;

use crate::det::DetMath;
use crate::vector::{add, cross, dot, sub};

/// How many pieces a curved edge is read in for where it crosses a line.
const STEPS: u32 = 64;

/// A line beside a joint, on one part's face. A unit direction is given as one.
#[derive(Clone, Copy, Debug)]
pub enum Track {
    /// On a flat face, `off` across (along the unit `way`, in the face) from the straight joint
    /// through `root` along the unit `along`. A place on it is its distance along from `root`.
    Straight {
        /// A point of the joint.
        root: [f64; 3],
        /// The joint's unit direction.
        along: [f64; 3],
        /// The unit way across the joint, in the face.
        way: [f64; 3],
        /// How far across the line lies.
        off: f64,
    },
    /// On a flat face of unit normal `n`, the circle of `radius` about `centre`. A place on it is
    /// its angle about `n` from the unit `y` (square to `n`), 0 to 2π.
    OnFlat {
        /// The circle's centre.
        centre: [f64; 3],
        /// The face's unit normal.
        n: [f64; 3],
        /// The unit way to angle 0.
        y: [f64; 3],
        /// The circle's radius.
        radius: f64,
    },
    /// On a round wall of `radius` about the axis through `centre` along the unit `n`, the circle
    /// `up` along it from `centre`; a place as on [`Track::OnFlat`].
    OnWall {
        /// A point of the wall's axis.
        centre: [f64; 3],
        /// The axis' unit direction.
        n: [f64; 3],
        /// The unit way to angle 0.
        y: [f64; 3],
        /// The wall's radius.
        radius: f64,
        /// How far along the axis the circle lies.
        up: f64,
    },
}

/// `v` times `k`, component by component.
fn times(v: [f64; 3], k: f64) -> [f64; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// `p` about the axis through `centre` along `n`: its angle from `y`, its distance from the axis
/// and its height along it.
fn turned(p: [f64; 3], centre: [f64; 3], n: [f64; 3], y: [f64; 3]) -> [f64; 3] {
    let w = sub(p, centre);
    let height = dot(w, n);
    let (a, b) = (dot(w, y), dot(w, cross(n, y)));
    [
        b.det_atan2(a).rem_euclid(TAU),
        (a * a + b * b).sqrt(),
        height,
    ]
}

/// Whether a place lies on the near side of the line.
fn near_side(at: &[f64; 3]) -> bool {
    at[1] < 0.0
}

impl Track {
    /// `p` as its place along the line, how far it lies across it (in the face) and how far off the
    /// face.
    #[must_use]
    pub fn place(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Track::Straight {
                root,
                along,
                way,
                off,
            } => {
                let w = sub(p, root);
                [dot(w, along), dot(w, way) - off, dot(w, cross(along, way))]
            }
            Track::OnFlat {
                centre,
                n,
                y,
                radius,
            } => {
                let [angle, far, height] = turned(p, centre, n, y);
                [angle, far - radius, height]
            }
            Track::OnWall {
                centre,
                n,
                y,
                radius,
                up,
            } => {
                let [angle, far, height] = turned(p, centre, n, y);
                [angle, height - up, far - radius]
            }
        }
    }

    /// The point of the line at place `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> [f64; 3] {
        let round = |centre: [f64; 3], n: [f64; 3], y: [f64; 3], radius: f64| {
            let out = add(times(y, t.det_cos()), times(cross(n, y), t.det_sin()));
            add(centre, times(out, radius))
        };
        match *self {
            Track::Straight {
                root,
                along,
                way,
                off,
            } => add(root, add(times(along, t), times(way, off))),
            Track::OnFlat {
                centre,
                n,
                y,
                radius,
            } => round(centre, n, y, radius),
            Track::OnWall {
                centre,
                n,
                y,
                radius,
                up,
            } => add(round(centre, n, y, radius), times(n, up)),
        }
    }

    /// Whether the edge read at `points` lies in the line's face, within `tol`. An edge that only
    /// ends on the face does not.
    #[must_use]
    pub fn holds(&self, points: &[[f64; 3]], tol: f64) -> bool {
        points.len() > 1 && points.iter().all(|&p| self.place(p)[2].abs() <= tol)
    }

    /// Whether the edge read at `points` may cross the line: it does between two of them, or both
    /// lie so near it that it may between. `straight`: the edge is a line; else it runs within
    /// `chord` of the lines between its points.
    #[must_use]
    pub fn may_cross(&self, points: &[[f64; 3]], straight: bool, chord: f64) -> bool {
        let level = straight && matches!(self, Track::Straight { .. });
        let slack = if straight { 0.0 } else { 2.0 * chord };
        points.windows(2).any(|w| {
            let &[p, q] = w else { return false };
            let (a, b) = (self.place(p), self.place(q));
            let d = sub(q, p);
            // (a place across the line changes no faster than the point moves)
            near_side(&a) != near_side(&b)
                || (!level && a[1].abs() + b[1].abs() <= dot(d, d).sqrt() + slack)
        })
    }

    /// The places where an edge crosses the line, in the edge's order: `curve` gives its points over
    /// `interval`. `straight` as for [`Track::may_cross`]. `None` where the curve gives no point.
    /// A curved edge is read at 64 steps and at its nearest place between them.
    #[must_use]
    pub fn crossings(
        &self,
        straight: bool,
        [a, b]: [f64; 2],
        curve: impl Fn(f64) -> Option<[f64; 3]>,
    ) -> Option<Vec<f64>> {
        let at = |t: f64| curve(t).map(|p| self.place(p));
        let steps = if straight { 2 } else { STEPS };
        let mut read = (0..=steps)
            .map(|i| {
                let t = a + (b - a) * f64::from(i) / f64::from(steps);
                Some((t, at(t)?))
            })
            .collect::<Option<Vec<(f64, [f64; 3])>>>()?;
        // where it comes nearest the line between places on one side of it, it may cross it twice
        // (a line across a ring, both ends outside)
        let mut between = Vec::new();
        for (i, (_, here)) in read.iter().enumerate() {
            let (Some(before), Some(after)) = (
                read.get(i.saturating_sub(1)),
                read.get((i + 1).min(read.len() - 1)),
            ) else {
                continue;
            };
            let side = near_side(here);
            let far = |place: &[f64; 3]| if side { -place[1] } else { place[1] };
            let nearest = [before, after]
                .iter()
                .all(|(_, place)| near_side(place) == side && far(here) <= far(place));
            if nearest {
                let t = lowest([before.0, after.0], |t| at(t).map(|p| far(&p)))?;
                let place = at(t)?;
                if near_side(&place) != side {
                    between.push((t, place));
                }
            }
        }
        read.extend(between);
        read.sort_by(|p, q| {
            if a <= b {
                p.0.total_cmp(&q.0)
            } else {
                q.0.total_cmp(&p.0)
            }
        });
        let mut out = Vec::new();
        for w in read.windows(2) {
            let &[(mut lo, first), (mut hi, last)] = w else {
                continue;
            };
            if near_side(&first) == near_side(&last) {
                continue;
            }
            for _ in 0..60 {
                let middle = 0.5 * (lo + hi);
                if near_side(&at(middle)?) == near_side(&first) {
                    lo = middle;
                } else {
                    hi = middle;
                }
            }
            out.push(at(hi)?[0]);
        }
        Some(out)
    }

    /// How long the edge read at `points` runs along the line, where all of it lies on it within
    /// `tol`; `None` for any other edge.
    #[must_use]
    pub fn length_along(&self, points: &[[f64; 3]], tol: f64) -> Option<f64> {
        let places: Vec<[f64; 3]> = points.iter().map(|&p| self.place(p)).collect();
        if places.len() < 2 || places.iter().any(|p| p[1].abs() > tol || p[2].abs() > tol) {
            return None;
        }
        let steps = places.windows(2).map(|w| match w {
            [p, q] => (q[0] - p[0]).abs(),
            _ => 0.0,
        });
        Some(match *self {
            Track::Straight { .. } => steps.sum(),
            // (a step over the place the angles start at: the short way round)
            Track::OnFlat { radius, .. } | Track::OnWall { radius, .. } => {
                radius * steps.map(|s| s.min(TAU - s)).sum::<f64>()
            }
        })
    }
}

/// `points` with the first of their two measures carried on by whole `turn`s, so that none lies more
/// than half a turn from the one before. As they are where `turn` is 0.
fn run_on(points: impl Iterator<Item = [f64; 2]>, turn: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [u, v] in points {
        let on = match out.last() {
            Some(last) if turn > 0.0 => u + turn * ((last[0] - u) / turn).round(),
            _ => u,
        };
        out.push([on, v]);
    }
    out
}

/// How far out from a joint its face reaches, openings in it apart. `edges`: the face's outline, each edge
/// as points `[how far along the joint, how far out from it]`; `ends`: the joint's. Of the edges that end
/// the face somewhere along the joint, each reaches as far as its nearest place there does, and the
/// farthest of them is meant: the edge beside a notch, not the notch's bottom, and the near end of an edge
/// at a slant, in however many pieces notches cut it. Edges no more than `tol` out lie on the joint.
/// Infinite where none ends it.
#[must_use]
pub fn ledge(edges: &[Vec<[f64; 2]>], ends: [f64; 2], tol: f64) -> f64 {
    outer_edge(edges, ends, tol).map_or(f64::INFINITY, |(low, _)| low)
}

/// [`ledge`] where the edge meant runs along the joint, more than out from it (at most 45 degrees off it):
/// the face's own outer edge, at a slant or not. `None` where it is one that ends the face across the joint.
#[must_use]
pub fn ledge_along(edges: &[Vec<[f64; 2]>], ends: [f64; 2], tol: f64) -> Option<f64> {
    let (low, [along, out]) = outer_edge(edges, ends, tol)?;
    (along.abs() >= out.abs()).then_some(low)
}

/// Where a joint's line comes onto a face over a straight side of its outline `edges` (as [`ledge`] takes
/// them) and where it leaves it over one: how far along the joint, and how far along it the side goes for
/// each unit out. The outermost ones; where the joint, between `ends`, ends over an opening in the outline, that
/// opening's side. `None` for an end where the line crosses no side, or a curved one. Points no more than
/// `tol` out lie on the joint, which does not cross a side there.
#[must_use]
pub fn sides_across(
    edges: &[Vec<[f64; 2]>],
    [from, to]: [f64; 2],
    tol: f64,
) -> [Option<[f64; 2]>; 2] {
    let mut crossed: Vec<(f64, Option<f64>)> = Vec::new();
    for edge in edges {
        for s in edge.windows(2) {
            let &[p, q] = s else { continue };
            if p[1].min(q[1]) >= -tol || p[1].max(q[1]) <= tol {
                continue;
            }
            let per = (q[0] - p[0]) / (q[1] - p[1]);
            crossed.push((p[0] - per * p[1], (edge.len() == 2).then_some(per)));
        }
    }
    crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
    // (off the face and on again by turns; not so where the line runs along a side: the outermost ones then)
    let inner = crossed
        .get(1..)
        .filter(|_| crossed.len().is_multiple_of(2))
        .unwrap_or_default();
    let over = |end: f64, side: &[(f64, Option<f64>)]| matches!(side, [off, on] if end >= off.0 - tol && end <= on.0 + tol);
    let opening = |end: f64| {
        inner
            .as_chunks::<2>()
            .0
            .iter()
            .map(<[_; 2]>::as_slice)
            .find(|side| over(end, side))
    };
    let first = opening(from)
        .and_then(<[_]>::last)
        .or_else(|| crossed.first());
    let last = opening(to)
        .and_then(<[_]>::first)
        .or_else(|| crossed.last());
    [first, last].map(|side| side.and_then(|&(at, per)| Some([at, per?])))
}

/// The sides of a flat face's outline `edges` (as [`Skin::drawn`] gives them) that are its own ends: all of
/// the outline lies to one side of each. A notch's sides are none. For each line the middle of a piece
/// of it and the unit way out over it; a curved edge gives one for each piece it is read in, with that
/// piece's start, which lies on the curve (its middle lies inside it).
#[must_use]
pub fn own_sides(edges: &[Vec<[f64; 2]>], tol: f64) -> Vec<([f64; 2], [f64; 2])> {
    let mut sides: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let off = |at: [f64; 2], out: [f64; 2], p: [f64; 2]| {
        (p[0] - at[0]) * out[0] + (p[1] - at[1]) * out[1]
    };
    for (s, bent) in edges
        .iter()
        .flat_map(|edge| edge.windows(2).map(move |s| (s, edge.len() > 2)))
    {
        let &[p, q] = s else { continue };
        let long = length(s);
        if long <= tol {
            continue;
        }
        let (at, d) = (
            if bent {
                p
            } else {
                [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])]
            },
            [(q[0] - p[0]) / long, (q[1] - p[1]) / long],
        );
        let ways = [[d[1], -d[0]], [-d[1], d[0]]];
        let own = ways
            .into_iter()
            .find(|&out| edges.iter().flatten().all(|&c| off(at, out, c) <= tol));
        let Some(out) = own else { continue };
        let known = |&(one, way): &([f64; 2], [f64; 2])| {
            off(one, way, p).abs() <= tol && off(one, way, q).abs() <= tol
        };
        if !sides.iter().any(known) {
            sides.push((at, out));
        }
    }
    sides
}

/// Every side of a flat face's outline `edges` (as [`own_sides`] takes them) longer than `tol`, its notches'
/// too: its middle, a unit way square to it and half its length, once for each of the two ways.
#[must_use]
pub fn rim_sides(edges: &[Vec<[f64; 2]>], tol: f64) -> Vec<([f64; 2], [f64; 2], f64)> {
    let mut sides = Vec::new();
    for s in edges.iter().flat_map(|edge| edge.windows(2)) {
        let &[p, q] = s else { continue };
        let long = length(s);
        if long <= tol {
            continue;
        }
        let at = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
        let d = [(q[0] - p[0]) / long, (q[1] - p[1]) / long];
        sides.push((at, [d[1], -d[0]], 0.5 * long));
        sides.push((at, [-d[1], d[0]], 0.5 * long));
    }
    sides
}

/// How far out from a joint its face reaches all along it, `most` at most: corners `[how far along the
/// joint, how far out]` from its one end to the other, two at one place where the face steps. `edges`, `ends`
/// and `tol` as [`ledge`] takes them. A dip between two places that reach farther is filled to the nearer
/// of the two, or along the edge at a slant that goes on past it: a notch and a waist are none, a face that
/// stays narrow up to its end is. `None` where the joint does not lie on the face somewhere.
#[must_use]
pub fn room_along(
    edges: &[Vec<[f64; 2]>],
    [from, to]: [f64; 2],
    most: f64,
    tol: f64,
) -> Option<Vec<[f64; 2]>> {
    let sides = || edges.iter().flat_map(|edge| edge.windows(2));
    // no side starts, ends or passes `most` between two of these, and none cross each other
    let mut cuts: Vec<f64> = edges.iter().flatten().map(|p| p[0]).collect();
    for s in sides() {
        let &[p, q] = s else { continue };
        if (p[1] < most) != (q[1] < most) {
            cuts.push(p[0] + (q[0] - p[0]) * (most - p[1]) / (q[1] - p[1]));
        }
    }
    cuts.retain(|t| *t > from && *t < to);
    cuts.extend([from, to]);
    cuts.sort_by(f64::total_cmp);
    let mut rooms: Vec<[f64; 2]> = Vec::new();
    for w in cuts.windows(2) {
        let &[a, b] = w else { continue };
        if b - a <= 1e-9 {
            continue;
        }
        let middle = 0.5 * (a + b);
        // the side that ends the face here, how far out it is at `a` and `b`; how many lie out there
        let mut nearest: Option<(f64, [f64; 2])> = None;
        let mut count = 0_usize;
        for s in sides() {
            let &[p, q] = s else { continue };
            if middle <= p[0].min(q[0]) || middle >= p[0].max(q[0]) {
                continue;
            }
            let out = |t: f64| p[1] + (q[1] - p[1]) * (t - p[0]) / (q[0] - p[0]);
            let far = out(middle);
            if far > tol {
                count += 1;
                if nearest.is_none_or(|(near, _)| far < near) {
                    nearest = Some((far, [out(a), out(b)]));
                }
            }
        }
        if count.is_multiple_of(2) {
            return None;
        }
        let (_, [at_a, at_b]) = nearest?;
        rooms.extend([[a, at_a.min(most)], [b, at_b.min(most)]]);
    }
    // from each end up to the farthest place it never falls
    let farthest = rooms
        .iter()
        .enumerate()
        .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))?
        .0;
    let mut filled = raised(rooms.iter().take(farthest + 1).copied());
    let mut back = raised(rooms.iter().skip(farthest).rev().copied());
    back.reverse();
    filled.extend(back);
    let mut corners: Vec<[f64; 2]> = Vec::new();
    for p in filled {
        if corners
            .last()
            .is_some_and(|last| length(&[*last, p]) <= 1e-9)
        {
            continue;
        }
        while let &[.., a, b] = corners.as_slice()
            && in_line(&[a, p], &[a, b], 1e-6)
        {
            corners.pop();
        }
        corners.push(p);
    }
    Some(corners)
}

/// The corner of the outline `edges` (as [`room_along`] takes them) that a joint ends at `at` = `[how far along it, how far out]`:
/// of those within `tol` of there along the joint the nearest one out, and where there is none the first one past it, on the
/// way `past` (1 on along the joint, -1 back, 0 neither).
#[must_use]
pub fn corner_at(edges: &[Vec<[f64; 2]>], at: [f64; 2], past: f64, tol: f64) -> Option<[f64; 2]> {
    let off = |p: &[f64; 2]| {
        let along = p[0] - at[0];
        let along = if along.abs() <= tol {
            0.0
        } else if past * along > 0.0 {
            along.abs()
        } else {
            f64::INFINITY
        };
        (along, (p[1] - at[1]).abs())
    };
    let corners = edges
        .iter()
        .flat_map(|edge| [edge.first(), edge.last()])
        .flatten()
        .filter(|p| off(p).0.is_finite());
    corners
        .min_by(|a, b| {
            off(a)
                .0
                .total_cmp(&off(b).0)
                .then(off(a).1.total_cmp(&off(b).1))
        })
        .copied()
}

/// The line `points`, its second measure never less than it was before; straight over a dip whose far side lies
/// on the line it came on.
fn raised(points: impl Iterator<Item = [f64; 2]>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut high = f64::NEG_INFINITY;
    let mut before: Option<[f64; 2]> = None;
    // how many of `out` there were before the dip
    let mut whole = 0;
    let goes_on = |line: &[[f64; 2]], p: [f64; 2]| {
        let Some((&b, rest)) = line.split_last() else {
            return false;
        };
        rest.iter()
            .rev()
            .find(|a| length(&[**a, b]) > 1e-9)
            .is_some_and(|&a| in_line(&[a, p], &[a, b], 1e-6))
    };
    for p in points {
        if let Some(last) = before
            && last[1] < high
            && p[1] > high
        {
            if out.get(..whole).is_some_and(|line| goes_on(line, p)) {
                out.truncate(whole);
            } else {
                out.push([
                    last[0] + (p[0] - last[0]) * (high - last[1]) / (p[1] - last[1]),
                    high,
                ]);
            }
        }
        high = high.max(p[1]);
        out.push([p[0], high]);
        if p[1] >= high {
            whole = out.len();
        }
        before = Some(p);
    }
    out
}

/// The turn (its sine, 15 degrees) up to which two sides of an outline are taken for chords of one curve.
const CHORDS: f64 = 0.258_819_045_102_520_8;

/// Places `by` past the middle of each side of `rooms` ([`room_along`]) that lies less than `most` out
/// somewhere, square to it. Where the side is a chord of a curve that bulges out, past the curve: it lies an
/// eighth of the chord times the turn beside it out there.
#[must_use]
pub fn past_room(rooms: &[[f64; 2]], most: f64, by: f64) -> Vec<[f64; 2]> {
    // how far the outline turns back towards the joint at the middle one of three corners
    let back = |corners: Option<&[[f64; 2]]>| -> f64 {
        let Some(&[a, b, c]) = corners else {
            return 0.0;
        };
        let (d, e) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let turn = (d[1] * e[0] - d[0] * e[1]) / (length(&[a, b]) * length(&[b, c])).max(1e-9);
        if turn > 0.0 && turn <= CHORDS {
            turn
        } else {
            0.0
        }
    };
    let past = rooms.windows(2).enumerate().filter_map(|(at, s)| {
        let &[p, q] = s else { return None };
        let long = length(s);
        if q[0] - p[0] <= 1e-9 || p[1].min(q[1]) >= most {
            return None;
        }
        let turn = back(at.checked_sub(1).and_then(|k| rooms.get(k..k + 3)))
            .max(back(rooms.get(at..at + 3)));
        // (an eighth, and a fifth of it more)
        let k = by / long + 0.15 * turn;
        Some([
            0.5 * (p[0] + q[0]) - k * (q[1] - p[1]),
            0.5 * (p[1] + q[1]) + k * (q[0] - p[0]),
        ])
    });
    past.collect()
}

/// The outline of a face that reaches as far out from a joint as `rooms` ([`room_along`]) say, `long` to
/// its other side and `long` past both ends: there its edge goes on as it came until it is half as far out
/// again or as near, and then along the joint. `None` for fewer than two corners.
#[must_use]
pub fn strip_along(rooms: &[[f64; 2]], long: f64) -> Option<Vec<[f64; 2]>> {
    let (&[first, second, ..], &[.., before, last]) = (rooms, rooms) else {
        return None;
    };
    // the corners past `end`, the nearer first; `inner`: the one before it
    let past = |end: [f64; 2], inner: [f64; 2], way: f64| {
        let rise = (end[1] - inner[1]) / (end[0] - inner[0]).abs().max(1e-9);
        let on = long.min(0.5 * end[1] / rise.abs());
        // (a step at the end itself does not go on)
        let (on, rise) = if on < 1e-3 { (long, 0.0) } else { (on, rise) };
        let near = [end[0] + way * on, end[1] + rise * on];
        [
            Some(near),
            (on < long).then_some([end[0] + way * long, near[1]]),
        ]
    };
    let mut outline = vec![[first[0] - long, -long], [last[0] + long, -long]];
    outline.extend(past(last, before, 1.0).into_iter().flatten().rev());
    outline.extend(rooms.iter().rev());
    outline.extend(past(first, second, -1.0).into_iter().flatten());
    Some(outline)
}

/// What the line through `at` square to the unit `out` leaves of the convex `shape` on its side away from
/// `out`.
#[must_use]
pub fn clipped(shape: &[[f64; 2]], at: [f64; 2], out: [f64; 2]) -> Vec<[f64; 2]> {
    let off = |p: [f64; 2]| (p[0] - at[0]) * out[0] + (p[1] - at[1]) * out[1];
    let mut left: Vec<[f64; 2]> = Vec::new();
    for (&p, &q) in shape.iter().zip(shape.iter().cycle().skip(1)) {
        let (a, b) = (off(p), off(q));
        if a <= 0.0 {
            left.push(p);
        }
        if (a < 0.0 && b > 0.0) || (a > 0.0 && b < 0.0) {
            let share = a / (a - b);
            left.push([p[0] + (q[0] - p[0]) * share, p[1] + (q[1] - p[1]) * share]);
        }
    }
    left
}

/// Whether the straight edges `a` and `b` lie on one line, within `tol`.
fn in_line(a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> bool {
    let (&[p, q], &[r, s]) = (a, b) else {
        return false;
    };
    let d = [q[0] - p[0], q[1] - p[1]];
    let long = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let on = |c: [f64; 2]| (d[0] * (c[1] - p[1]) - d[1] * (c[0] - p[0])).abs() <= tol * long;
    long > tol && on(r) && on(s)
}

/// The edge [`ledge`] means: how far out its nearest place is, and the way from its one end to the other.
fn outer_edge(edges: &[Vec<[f64; 2]>], [from, to]: [f64; 2], tol: f64) -> Option<(f64, [f64; 2])> {
    let places = edges.iter().flatten().map(|p| p[0]);
    let mut cuts: Vec<f64> = places.filter(|t| *t > from && *t < to).collect();
    cuts.extend([from, to]);
    cuts.sort_by(f64::total_cmp);
    let mut least = vec![f64::INFINITY; edges.len()];
    for w in cuts.windows(2) {
        let &[a, b] = w else { continue };
        if b - a <= 1e-9 {
            continue;
        }
        let middle = 0.5 * (a + b);
        // the edge that ends the face here: how far out at the middle, which it is, its nearest place
        let mut nearest: Option<(f64, usize, f64)> = None;
        for (k, edge) in edges.iter().enumerate() {
            for s in edge.windows(2) {
                let &[p, q] = s else { continue };
                if middle <= p[0].min(q[0]) || middle >= p[0].max(q[0]) {
                    continue;
                }
                let out = |t: f64| p[1] + (q[1] - p[1]) * (t - p[0]) / (q[0] - p[0]);
                let far = out(middle);
                if far > tol && nearest.is_none_or(|(near, ..)| far < near) {
                    nearest = Some((far, k, out(a).min(out(b))));
                }
            }
        }
        // (the pieces a notch leaves of one edge are one)
        if let Some((_, k, low)) = nearest
            && let Some(edge) = edges.get(k)
            && let Some(slot) = edges
                .iter()
                .position(|one| in_line(one, edge, tol))
                .or(Some(k))
                .and_then(|first| least.get_mut(first))
        {
            *slot = slot.min(low);
        }
    }
    let reached = edges.iter().zip(least).filter(|(_, low)| low.is_finite());
    let (edge, low) = reached.max_by(|a, b| a.1.total_cmp(&b.1))?;
    let (first, last) = (edge.first()?, edge.last()?);
    Some((low, [last[0] - first[0], last[1] - first[1]]))
}

/// How far a face with the outline `points` (seen from the middle of a circle on it, which they go round)
/// reaches from that middle every way, notches in it apart: the least distance to the sides of the
/// smallest shape without a dent that holds them. Infinite for fewer than three.
#[must_use]
pub fn reach_all_round(points: &[[f64; 2]]) -> f64 {
    let mut points = points.to_vec();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return f64::INFINITY;
    }
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    // its one side and then its other, each from the points in order
    let side = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut kept: Vec<[f64; 2]> = Vec::new();
        for p in points {
            while let &[.., a, b] = kept.as_slice()
                && turn(a, b, p) <= 0.0
            {
                kept.pop();
            }
            kept.push(p);
        }
        kept
    };
    let sides = [
        side(&mut points.iter().copied()),
        side(&mut points.iter().rev().copied()),
    ];
    let far = sides
        .iter()
        .flat_map(|side| side.windows(2))
        .filter_map(|w| {
            let &[a, b] = w else { return None };
            let d = [b[0] - a[0], b[1] - a[1]];
            Some((a[0] * d[1] - a[1] * d[0]).abs() / (d[0] * d[0] + d[1] * d[1]).sqrt())
        });
    far.fold(f64::INFINITY, f64::min)
}

/// How far out a face still reaches at an end of a joint that one of its `edges` (as [`ledge`] takes them)
/// falls to from more than `toe` out: a gusset's nose, or its point (0). `None` where none does. An edge
/// that steps down short of the end is a cut in the face, no nose.
#[must_use]
pub fn falls_to_end(edges: &[Vec<[f64; 2]>], ends: [f64; 2], toe: f64, tol: f64) -> Option<f64> {
    let [from, to] = ends;
    let mut lowest: Option<f64> = None;
    for (end, way) in [(from, 1.0), (to, -1.0)] {
        for edge in edges
            .iter()
            .filter(|edge| edge.iter().any(|p| p[1] > toe && way * (p[0] - end) > tol))
        {
            for s in edge.windows(2) {
                let &[p, q] = s else { continue };
                let (lo, hi) = (p[0].min(q[0]), p[0].max(q[0]));
                if hi - lo <= tol || end < lo - tol || end > hi + tol {
                    continue;
                }
                let share = ((end - p[0]) / (q[0] - p[0])).clamp(0.0, 1.0);
                let out = p[1] + (q[1] - p[1]) * share;
                if out < toe && out >= -tol {
                    lowest = Some(lowest.map_or(out, |low| low.min(out)));
                }
            }
        }
    }
    lowest
}

/// A part's flat face, or its round one unrolled, on which lines are drawn in two measures (mm).
#[derive(Clone, Copy, Debug)]
pub enum Skin {
    /// The plane through `origin` with the unit axes `x` and `y`, square to each other.
    Flat {
        /// A point of the plane.
        origin: [f64; 3],
        /// Its first axis.
        x: [f64; 3],
        /// Its second axis.
        y: [f64; 3],
    },
    /// The round face of `radius` about the axis through `origin` along the unit `axis`: a point's
    /// measures are how far round it lies from the unit way `x` (square to the axis), and how far along.
    Round {
        /// A point of the axis.
        origin: [f64; 3],
        /// Its unit direction.
        axis: [f64; 3],
        /// The way the first measure starts at.
        x: [f64; 3],
        /// The face's radius.
        radius: f64,
    },
}

impl Skin {
    /// The flat skin through `origin` square to the unit `n`, or the round one of `radius` about the
    /// axis through `origin` along the unit `n`. `None` where `n` has no length.
    #[must_use]
    pub fn new(origin: [f64; 3], n: [f64; 3], radius: Option<f64>) -> Option<Self> {
        let across = if n[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let x = cross(n, across);
        let long = dot(x, x).sqrt();
        if long.is_nan() || long <= 1e-9 {
            return None;
        }
        let x = times(x, 1.0 / long);
        Some(match radius {
            None => Skin::Flat {
                origin,
                x,
                y: cross(n, x),
            },
            Some(radius) => Skin::Round {
                origin,
                axis: n,
                x,
                radius,
            },
        })
    }

    /// `p`'s two measures on the skin, and how far off it `p` lies.
    #[must_use]
    pub fn place(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Skin::Flat { origin, x, y } => {
                let w = sub(p, origin);
                [dot(w, x), dot(w, y), dot(w, cross(x, y))]
            }
            Skin::Round {
                origin,
                axis,
                x,
                radius,
            } => {
                let [angle, far, height] = turned(p, origin, axis, x);
                [angle * radius, height, far - radius]
            }
        }
    }

    /// The point of the skin with the measures `at`.
    #[must_use]
    pub fn at(&self, at: [f64; 2]) -> [f64; 3] {
        match *self {
            Skin::Flat { origin, x, y } => add(origin, add(times(x, at[0]), times(y, at[1]))),
            Skin::Round {
                origin,
                axis,
                x,
                radius,
            } => {
                let angle = at[0] / radius;
                let out = add(
                    times(x, angle.det_cos()),
                    times(cross(axis, x), angle.det_sin()),
                );
                add(origin, add(times(axis, at[1]), times(out, radius)))
            }
        }
    }

    /// The unit way off the skin at the measures `at` (away from a round one's axis).
    #[must_use]
    pub fn off(&self, at: [f64; 2]) -> [f64; 3] {
        match *self {
            Skin::Flat { x, y, .. } => cross(x, y),
            Skin::Round {
                axis, x, radius, ..
            } => {
                let angle = at[0] / radius;
                add(
                    times(x, angle.det_cos()),
                    times(cross(axis, x), angle.det_sin()),
                )
            }
        }
    }

    /// Once round the skin, in its first measure; 0 on a flat one.
    #[must_use]
    pub fn turn(&self) -> f64 {
        match *self {
            Skin::Flat { .. } => 0.0,
            Skin::Round { radius, .. } => TAU * radius,
        }
    }

    /// The edge read at `points` as a line drawn on the skin; `None` where it leaves it by more than `tol`.
    #[must_use]
    pub fn drawn(&self, points: &[[f64; 3]], tol: f64) -> Option<Vec<[f64; 2]>> {
        let places: Vec<[f64; 3]> = points.iter().map(|&p| self.place(p)).collect();
        if places.len() < 2 || places.iter().any(|p| p[2].abs() > tol) {
            return None;
        }
        Some(run_on(places.iter().map(|p| [p[0], p[1]]), self.turn()))
    }
}

/// How far along `line` (points in two measures) each of the lines `others` crosses it, or ends within `tol`
/// short of it, in any order.
/// `turn`: once round a skin that closes on itself in the first measure ([`Skin::turn`]), else 0.
#[must_use]
pub fn crossed(line: &[[f64; 2]], others: &[Vec<[f64; 2]>], turn: f64, tol: f64) -> Vec<f64> {
    let shifts: &[f64] = if turn > 0.0 {
        &[-2.0, -1.0, 0.0, 1.0, 2.0]
    } else {
        &[0.0]
    };
    let mut out = Vec::new();
    let mut before = 0.0;
    for w in line.windows(2) {
        let &[p, q] = w else { continue };
        let d = [q[0] - p[0], q[1] - p[1]];
        let long = (d[0] * d[0] + d[1] * d[1]).sqrt();
        for s in others.iter().flat_map(|other| other.windows(2)) {
            let &[a, b] = s else { continue };
            let e = [b[0] - a[0], b[1] - a[1]];
            let slope = d[0] * e[1] - d[1] * e[0];
            if slope.abs() <= 1e-12 {
                continue;
            }
            let slack = tol / (e[0] * e[0] + e[1] * e[1]).sqrt();
            for k in shifts {
                let v = [a[0] + k * turn - p[0], a[1] - p[1]];
                let on = (v[0] * e[1] - v[1] * e[0]) / slope;
                let across = (v[0] * d[1] - v[1] * d[0]) / slope;
                if (0.0..=1.0).contains(&on) && (-slack..=1.0 + slack).contains(&across) {
                    out.push(before + on * long);
                }
            }
        }
        before += long;
    }
    out
}

/// Whether `p` lies inside the closed `line` (its last point on its first). `turn` as [`crossed`] takes it.
#[must_use]
pub fn encloses(line: &[[f64; 2]], p: [f64; 2], turn: f64) -> bool {
    let shifts: &[f64] = if turn > 0.0 {
        &[-2.0, -1.0, 0.0, 1.0, 2.0]
    } else {
        &[0.0]
    };
    shifts.iter().any(|k| {
        let u = p[0] + k * turn;
        // (how many of its sides a line from the point on the first measure's way crosses: odd inside)
        let sides = line.windows(2).filter(|w| {
            let &[a, b] = *w else { return false };
            (a[1] > p[1]) != (b[1] > p[1])
                && u < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        });
        sides.count() % 2 == 1
    })
}

/// How long `line` is, drawn in two measures.
#[must_use]
pub fn length(line: &[[f64; 2]]) -> f64 {
    let step = |w: &[[f64; 2]]| {
        let &[p, q] = w else { return 0.0 };
        let d = [q[0] - p[0], q[1] - p[1]];
        (d[0] * d[0] + d[1] * d[1]).sqrt()
    };
    line.windows(2).map(step).sum()
}

/// The point `far` along `line` from its first point, and the unit way the line runs there. `None` for a
/// line of no length.
#[must_use]
pub fn along(line: &[[f64; 2]], far: f64) -> Option<([f64; 2], [f64; 2])> {
    let mut before = 0.0;
    let mut found = None;
    for w in line.windows(2) {
        let &[p, q] = w else { continue };
        let d = [q[0] - p[0], q[1] - p[1]];
        let long = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if long <= 1e-12 {
            continue;
        }
        let way = [d[0] / long, d[1] / long];
        let on = (far - before).clamp(0.0, long);
        found = Some(([p[0] + way[0] * on, p[1] + way[1] * on], way));
        if far <= before + long {
            break;
        }
        before += long;
    }
    found
}

/// A place in `[lo, hi]` where `f` is lowest, where it falls and then rises there; the first found
/// where it is under 0.
fn lowest([mut lo, mut hi]: [f64; 2], f: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    for _ in 0..48 {
        let third = (hi - lo) / 3.0;
        let (a, b) = (lo + third, hi - third);
        let (at_a, at_b) = (f(a)?, f(b)?);
        if at_a < 0.0 {
            return Some(a);
        }
        if at_b < 0.0 {
            return Some(b);
        }
        if at_a <= at_b {
            hi = b;
        } else {
            lo = a;
        }
    }
    Some(0.5 * (lo + hi))
}

/// The pieces of a line between the places `cuts` (in any order): from one of `ends` to the other,
/// a cut within `least` of an end left out; without `ends` round a circle, from the first cut to
/// itself a turn on (the whole circle from 0 where there is none).
#[must_use]
pub fn pieces(mut cuts: Vec<f64>, ends: Option<[f64; 2]>, least: f64) -> Vec<[f64; 2]> {
    if let Some([from, to]) = ends {
        cuts.retain(|c| *c > from + least && *c < to - least);
        cuts.extend([from, to]);
    }
    cuts.sort_by(f64::total_cmp);
    if ends.is_none() {
        let first = cuts.first().copied().unwrap_or(0.0);
        if cuts.is_empty() {
            cuts.push(first);
        }
        cuts.push(first + TAU);
    }
    cuts.windows(2)
        .filter_map(|w| match *w {
            [a, b] if b > a => Some([a, b]),
            _ => None,
        })
        .collect()
}

/// The stretches the `pieces` that are `held` make, neighbours put together, the ones no longer than
/// `least` left out. `closed`: the last piece runs on into the first, a turn on.
#[must_use]
pub fn stretches(pieces: &[[f64; 2]], held: &[bool], closed: bool, least: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut open = false;
    for (&[a, b], &on) in pieces.iter().zip(held) {
        match out.last_mut() {
            Some(last) if on && open => last[1] = b,
            _ if on => out.push([a, b]),
            _ => {}
        }
        open = on;
    }
    if closed && out.len() > 1 && held.first() == Some(&true) && held.last() == Some(&true) {
        let first = out.remove(0);
        if let Some(last) = out.last_mut() {
            last[1] = first[1] + TAU;
        }
    }
    out.retain(|[a, b]| b - a > least);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 3], b: [f64; 3]) -> impl Fn(f64) -> Option<[f64; 3]> {
        move |t| Some(add(a, times(sub(b, a), t)))
    }

    fn close(got: &[f64], want: &[f64], tol: f64) {
        assert!(
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < tol),
            "{got:?}, not {want:?}"
        );
    }

    /// Beside a joint along x, 0.1 off it in y: a slanted edge from (10, -5) to (20, 5) crosses y =
    /// 0.1 at x = 15.1; one along the joint crosses nothing.
    #[test]
    fn a_line_crosses_a_straight_track_once() {
        let track = Track::Straight {
            root: [0.0; 3],
            along: [1.0, 0.0, 0.0],
            way: [0.0, 1.0, 0.0],
            off: 0.1,
        };
        let (a, b) = ([10.0, -5.0, 0.0], [20.0, 5.0, 0.0]);
        assert!(track.holds(&[a, b], 0.05) && track.may_cross(&[a, b], true, 0.1));
        close(
            &track.crossings(true, [0.0, 1.0], line(a, b)).unwrap(),
            &[15.1],
            1e-9,
        );
        assert!(!track.may_cross(&[[0.0; 3], [120.0, 0.0, 0.0]], true, 0.1));
        assert!(!track.holds(&[a, [10.0, -5.0, 8.0]], 0.05));
        assert!(
            (track
                .length_along(&[[0.0; 3], [50.0, 0.0, 0.0]], 0.2)
                .unwrap()
                - 50.0)
                .abs()
                < 1e-12
        );
    }

    /// Round a circle of 25 the line x = 5, from y = -60 to 60, both its ends outside: crossed at
    /// asin(5 / 25) from y each way, the angles counted about z from y (towards -x): 2π less it and π
    /// more it. A circle of radius 6 about (0, 25) crosses it where |p| = 25 on both: at 2 asin(3 / 25)
    /// from y each way.
    #[test]
    fn a_line_and_a_circle_cross_a_ring_twice() {
        let track = Track::OnFlat {
            centre: [0.0; 3],
            n: [0.0, 0.0, 1.0],
            y: [0.0, 1.0, 0.0],
            radius: 25.0,
        };
        let (a, b) = ([5.0, -60.0, 0.0], [5.0, 60.0, 0.0]);
        assert!(track.may_cross(&[a, b], true, 0.1));
        let across = 0.2_f64.det_asin();
        let mut got = track.crossings(true, [0.0, 1.0], line(a, b)).unwrap();
        got.sort_by(f64::total_cmp);
        close(&got, &[std::f64::consts::PI + across, TAU - across], 1e-9);
        let hole = |t: f64| Some([6.0 * t.det_sin(), 25.0 + 6.0 * t.det_cos(), 0.0]);
        let mut got = track.crossings(false, [0.0, TAU], hole).unwrap();
        got.sort_by(f64::total_cmp);
        let half = 2.0 * 0.12_f64.det_asin();
        close(&got, &[half, TAU - half], 1e-9);
        for t in [0.3, 2.0, 5.5] {
            assert!((track.place(track.at(t))[0] - t).abs() < 1e-12);
        }
    }

    /// A face 30 out beside a joint 100 long, a notch 20 wide in it down to 10: it reaches 30, the notch
    /// apart. With its last 25 cut away at a slant down to 12 it still does. An edge at a slant all along, from 30
    /// to 12, reaches 12. A plate 100 by 160 reaches 50 all round from its middle, a notch in one side or not.
    #[test]
    fn a_ledge_reaches_past_the_notches_in_it() {
        let edges = |points: &[[f64; 2]]| -> Vec<Vec<[f64; 2]>> {
            points.windows(2).map(<[_]>::to_vec).collect()
        };
        let ends = [0.0, 100.0];
        let notched = edges(&[
            [0.0, 30.0],
            [40.0, 30.0],
            [40.0, 10.0],
            [60.0, 10.0],
            [60.0, 30.0],
            [100.0, 30.0],
        ]);
        close(&[ledge(&notched, ends, 0.05)], &[30.0], 1e-9);
        let cut = edges(&[[0.0, 30.0], [75.0, 30.0], [100.0, 12.0]]);
        close(&[ledge(&cut, ends, 0.05)], &[30.0], 1e-9);
        close(
            &[ledge(&edges(&[[0.0, 30.0], [100.0, 12.0]]), ends, 0.05)],
            &[12.0],
            1e-9,
        );
        assert_eq!(ledge(&[], ends, 0.05), f64::INFINITY);

        // the edge at a slant from 10 to 50, a notch in it down to 5: 10 all the same, and it runs along
        // the joint. One at 60 degrees to the joint, from 1 out at its end, ends the face across it
        let slant = [
            [0.0, 10.0],
            [40.0, 26.0],
            [40.0, 5.0],
            [60.0, 5.0],
            [60.0, 34.0],
            [100.0, 50.0],
        ];
        close(
            &[ledge_along(&edges(&slant), ends, 0.05).unwrap()],
            &[10.0],
            1e-9,
        );
        let steep = 3.0_f64.sqrt();
        assert_eq!(
            ledge_along(
                &edges(&[[100.0, 1.0], [0.0, 1.0 + 100.0 * steep]]),
                ends,
                0.05
            ),
            None
        );

        // a strip 60 wide that a joint crosses at 60 degrees to its sides, the origin in its middle: 60 / sin 60 =
        // 69.282 long, each side going cot 60 = 0.57735 along the joint for each mm out; a round side is told of
        // by none
        let half = 60.0 / steep;
        let side = |at: f64| vec![[at - 100.0 / steep, -100.0], [at + 100.0 / steep, 100.0]];
        let whole = [-100.0, 100.0];
        let [first, last] = sides_across(&[side(half), side(-half)], whole, 0.05);
        close(&first.unwrap(), &[-half, 1.0 / steep], 1e-9);
        close(&last.unwrap(), &[half, 1.0 / steep], 1e-9);
        let round = vec![[9.0, -5.0], [10.0, 0.5], [9.0, 5.0]];
        assert_eq!(sides_across(&[round], whole, 0.05), [None, None]);
        // two such strips in one outline, 10 apart: a joint that ends between them, or right at one,
        // ends at the side there (W948f)
        let two = [0.0, 60.0, 70.0, 130.0].map(side);
        for (ends, sides) in [
            ([-9.0, 65.0], [0.0, 60.0]),
            ([65.0, 200.0], [70.0, 130.0]),
            ([0.0, 60.0], [0.0, 60.0]),
            ([-9.0, 200.0], [0.0, 130.0]),
        ] {
            close(
                &sides_across(&two, ends, 0.05).map(|side| side.unwrap()[0]),
                &sides,
                1e-9,
            );
        }

        let plate = [[50.0, -80.0], [50.0, 80.0], [-50.0, 80.0], [-50.0, -80.0]];
        close(&[reach_all_round(&plate)], &[50.0], 1e-9);
        let notch = [[50.0, -5.0], [35.0, -5.0], [35.0, 5.0], [50.0, 5.0]];
        close(
            &[reach_all_round(&[&plate[..], &notch[..]].concat())],
            &[50.0],
            1e-9,
        );
        assert_eq!(reach_all_round(&plate[..2]), f64::INFINITY);
    }

    /// A plate 100 by 50 with a corner 20 x 20 cut off and a notch in its long side: five sides of its own, the
    /// notched one once, the notch none. A square of 10 cut along x + y = 15 keeps 100 - 12.5.
    #[test]
    fn a_plate_s_own_sides_leave_its_notches_out() {
        let rim = [
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 30.0],
            [80.0, 50.0],
            [60.0, 50.0],
            [60.0, 40.0],
            [40.0, 40.0],
            [40.0, 50.0],
            [0.0, 50.0],
        ];
        let edges: Vec<Vec<[f64; 2]>> = (0..rim.len())
            .map(|k| vec![rim[k], rim[(k + 1) % rim.len()]])
            .collect();
        let sides = own_sides(&edges, 1e-3);
        assert_eq!(sides.len(), 5, "{sides:?}");
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(
            sides
                .iter()
                .any(|(at, out)| (at[0] - 90.0).abs() < 1e-9 && (out[0] - half).abs() < 1e-9)
        );
        // (a curved edge in two pieces: each with its start, a place on the curve)
        let bent = own_sides(
            &[
                vec![[0.0, 0.0], [10.0, 0.0]],
                vec![[10.0, 0.0], [6.0, 4.0], [0.0, 0.0]],
            ],
            1e-3,
        );
        assert_eq!(
            bent.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
            [[5.0, 0.0], [10.0, 0.0], [6.0, 4.0]]
        );
        let left = clipped(
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            [7.5, 7.5],
            [half, half],
        );
        let twice: f64 = (0..left.len())
            .map(|k| (left[k], left[(k + 1) % left.len()]))
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum();
        assert!(
            left.len() == 5 && (0.5 * twice - 87.5).abs() < 1e-9,
            "{left:?}"
        );
    }

    /// W884: room beside a joint 100 long, 55 at most. A plate 50 wide tapering to 10 over 60 and then 10 wide: 50, 10 at
    /// 60, 10; so with a notch in its narrow part. 10 wide for 50, then widening to 60, which passes 55 at 95. A notch
    /// and a waist between wide places are filled; a step stays one. Off the face there is none. Its strip goes on past
    /// its start up to 50 + 25 at 37.5 before it (it rises 2 in 3) and past its end 10 wide.
    #[test]
    fn a_plate_s_room_stays_narrow_to_its_end_w884() {
        let room = |top: &[[f64; 2]], from: f64| {
            let rim: Vec<[f64; 2]> = [[0.0, -20.0]]
                .iter()
                .chain(top)
                .chain(&[[100.0, -20.0], [0.0, -20.0]])
                .copied()
                .collect();
            let edges: Vec<Vec<[f64; 2]>> = rim.windows(2).map(<[_]>::to_vec).collect();
            room_along(&edges, [from, 100.0], 55.0, 0.005)
        };
        let same = |got: Option<Vec<[f64; 2]>>, want: &[[f64; 2]]| {
            let got = got.unwrap();
            assert_eq!(got.len(), want.len(), "{got:?}, not {want:?}");
            close(&got.concat(), &want.concat(), 1e-9);
        };
        let tapered = [[0.0, 50.0], [60.0, 10.0], [100.0, 10.0]];
        same(room(&tapered, 0.0), &tapered);
        same(
            room(
                &[
                    [0.0, 50.0],
                    [60.0, 10.0],
                    [70.0, 10.0],
                    [70.0, 5.0],
                    [90.0, 5.0],
                    [90.0, 10.0],
                    [100.0, 10.0],
                ],
                0.0,
            ),
            &tapered,
        );
        same(
            room(&[[0.0, 10.0], [50.0, 10.0], [100.0, 60.0]], 0.0),
            &[[0.0, 10.0], [50.0, 10.0], [95.0, 55.0], [100.0, 55.0]],
        );
        // (a notch in an edge at a slant: the edge goes on over it)
        same(
            room(
                &[
                    [0.0, 10.0],
                    [40.0, 26.0],
                    [40.0, 5.0],
                    [60.0, 5.0],
                    [60.0, 34.0],
                    [100.0, 50.0],
                ],
                0.0,
            ),
            &[[0.0, 10.0], [100.0, 50.0]],
        );
        same(
            room(
                &[
                    [0.0, 40.0],
                    [30.0, 40.0],
                    [40.0, 10.0],
                    [60.0, 10.0],
                    [70.0, 40.0],
                    [100.0, 40.0],
                ],
                0.0,
            ),
            &[[0.0, 40.0], [100.0, 40.0]],
        );
        same(
            room(
                &[[0.0, 40.0], [60.0, 40.0], [60.0, 10.0], [100.0, 10.0]],
                0.0,
            ),
            &[[0.0, 40.0], [60.0, 40.0], [60.0, 10.0], [100.0, 10.0]],
        );
        assert_eq!(room(&tapered, -5.0), None);
        // (the corners a weld beside a step ends at: the one on the narrow side, and past each end the outline's own)
        let stepped = [
            vec![[-5.0, 40.0], [60.0, 40.0]],
            vec![[60.0, 40.0], [60.0, 10.0]],
            vec![[60.0, 10.0], [100.0, 10.0]],
        ];
        assert_eq!(
            corner_at(&stepped, [60.0, 10.0], 0.0, 0.05),
            Some([60.0, 10.0])
        );
        assert_eq!(
            corner_at(&stepped, [0.0, 40.0], -1.0, 0.05),
            Some([-5.0, 40.0])
        );
        assert_eq!(
            corner_at(&stepped, [100.0, 10.0], 1.0, 0.05),
            Some([100.0, 10.0])
        );
        assert_eq!(corner_at(&stepped, [30.0, 40.0], 0.0, 0.05), None);
        close(&past_room(&tapered, 45.0, 1.0)[1], &[80.0, 11.0], 1e-9);
        // (W884b: two chords of a bulge, the sine of the turn between them 0.190617: the first, 10.04988 long, 0.28735 farther)
        close(
            &past_room(&[[0.0, 10.0], [10.0, 9.0], [20.0, 6.0]], 45.0, 1.0)[0],
            &[5.128_096, 10.780_964],
            1e-5,
        );
        let strip = [
            [-60.0, -60.0],
            [160.0, -60.0],
            [160.0, 10.0],
            [100.0, 10.0],
            [60.0, 10.0],
            [0.0, 50.0],
            [-37.5, 75.0],
            [-60.0, 75.0],
        ];
        same(strip_along(&tapered, 60.0), &strip);
        assert_eq!(rim_sides(&[tapered.to_vec()], 1e-3).len(), 4);
    }

    /// A gusset 80 long with a nose 5 high at one end, its slope up to 85 at the other: a toe 7 up runs off it
    /// down to the nose. A web whose last 20 are cut down to 5 has no nose there: the cut's upright side ends its top edge.
    #[test]
    fn a_slope_falls_to_the_joint_s_end_and_a_step_does_not() {
        let gusset = vec![
            vec![[80.0, 0.0], [80.0, 5.0]],
            vec![[80.0, 5.0], [0.0, 85.0]],
            vec![[0.0, 85.0], [0.0, 0.0]],
        ];
        assert_eq!(falls_to_end(&gusset, [0.0, 80.0], 7.0, 0.05), Some(5.0));
        assert_eq!(falls_to_end(&gusset, [0.0, 80.0], 4.9, 0.05), None);
        let web = vec![
            vec![[0.0, 40.0], [60.0, 40.0]],
            vec![[60.0, 40.0], [60.0, 5.0]],
            vec![[60.0, 5.0], [80.0, 5.0]],
        ];
        assert_eq!(falls_to_end(&web, [0.0, 80.0], 7.0, 0.05), None);
    }

    /// A line along x on a flat skin crosses the two sides of a notch 5 wide, 12 and 17 along it. Unrolled
    /// from a cylinder of 10, a line round it a quarter turn each side of where the angles start crosses the side
    /// of a slot there halfway, 5 pi along.
    #[test]
    fn lines_on_a_flat_and_a_round_skin_cross() {
        let flat = Skin::new([3.0, 0.0, 2.0], [0.0, 0.0, 1.0], None).unwrap();
        let line = |a: [f64; 3], b: [f64; 3]| flat.drawn(&[a, b], 0.05).unwrap();
        let toe = line([0.0, 4.0, 2.0], [30.0, 4.0, 2.0]);
        let sides = [
            line([12.0, 0.0, 2.0], [12.0, 9.0, 2.0]),
            line([17.0, 9.0, 2.0], [17.0, 3.0, 2.0]),
            line([20.0, 5.0, 2.0], [20.0, 9.0, 2.0]),
        ];
        let mut got = crossed(&toe, &sides, flat.turn(), 0.05);
        got.sort_by(f64::total_cmp);
        close(&got, &[12.0, 17.0], 1e-9);
        assert!((length(&toe) - 30.0).abs() < 1e-9);
        let (at, way) = along(&toe, 12.0).unwrap();
        let (p, q) = (flat.at(at), flat.at([at[0] + way[0], at[1] + way[1]]));
        close(&p, &[12.0, 4.0, 2.0], 1e-9);
        close(&sub(q, p), &[1.0, 0.0, 0.0], 1e-9);
        assert!(flat.drawn(&[[0.0; 3], [1.0, 0.0, 2.0]], 0.05).is_none());

        let round = Skin::new([0.0; 3], [0.0, 0.0, 1.0], Some(10.0)).unwrap();
        let on = |angle: f64, z: f64| {
            let start = round.at([0.0, 0.0]);
            let side = cross([0.0, 0.0, 1.0], start);
            add(
                add(times(start, angle.det_cos()), times(side, angle.det_sin())),
                [0.0, 0.0, z],
            )
        };
        let quarter = std::f64::consts::FRAC_PI_2;
        let toe: Vec<[f64; 3]> = (0..=20)
            .map(|k| on(quarter * (f64::from(k) / 10.0 - 1.0), 5.0))
            .collect();
        let toe = round.drawn(&toe, 0.05).unwrap();
        let slot = round.drawn(&[on(0.0, 0.0), on(0.0, 9.0)], 0.05).unwrap();
        let got = crossed(&toe, &[slot], round.turn(), 0.05);
        assert!(
            !got.is_empty() && got.iter().all(|t| (t - 10.0 * quarter).abs() < 1e-9),
            "{got:?}"
        );
        close(
            &round.off([10.0 * quarter, 3.0]),
            &times(on(quarter, 0.0), 0.1),
            1e-9,
        );

        // a square of 4 about (1, 2) holds its middle and not a point 3 beside it, but once a turn of 20 on
        let square = [
            [-1.0, 0.0],
            [3.0, 0.0],
            [3.0, 4.0],
            [-1.0, 4.0],
            [-1.0, 0.0],
        ];
        assert!(
            encloses(&square, [1.0, 2.0], 0.0)
                && !encloses(&square, [4.0, 2.0], 0.0)
                && !encloses(&square, [1.0, 5.0], 0.0)
        );
        assert!(encloses(&square, [21.0, 2.0], 20.0) && !encloses(&square, [21.0, 2.0], 0.0));
    }

    /// Openings at 20 to 40 and 80 to 100 of a joint 120 long leave three stretches; a cut at its end
    /// makes no piece. Round a ring one opening leaves one stretch, over the place the angles start at.
    #[test]
    fn the_held_pieces_go_together_between_the_openings() {
        let cuts = vec![100.0, 20.0, 0.0, 40.0, 60.0, 80.0, 119.95];
        let of = pieces(cuts, Some([0.0, 120.0]), 0.1);
        assert_eq!(of.len(), 6);
        let held = [true, false, true, true, false, true];
        assert_eq!(
            stretches(&of, &held, false, 0.1),
            [[0.0, 20.0], [40.0, 80.0], [100.0, 120.0]]
        );
        let of = pieces(vec![1.5, 1.0, 4.0], None, 0.001);
        close(
            &stretches(&of, &[false, true, true], true, 0.001).concat(),
            &[1.5, 1.0 + TAU],
            1e-12,
        );
        let of = pieces(vec![1.0, 1.5], None, 0.001);
        assert_eq!(
            stretches(&of, &[true, true], true, 0.001),
            [[1.0, 1.0 + TAU]]
        );
        assert_eq!(pieces(Vec::new(), None, 0.001), [[0.0, TAU]]);
    }
}
