//! The walls an open chain of lines and arcs sweeps when they lean to one side as they rise: the
//! walls of a tapered surface extrude of curves that do not close (tangency-labs/solidcraft#38665).
//!
//! At a part `f` (0 to 1) of the way up, each curve stands moved `f` times the *run* to its
//! right, as the curves of a counter-clockwise profile move when a taper grows it: a line along
//! its own direction, an arc on its own circle's centre. So a line's wall is flat and an arc's is
//! a piece of a cone. Two lines meeting at a corner run on, or are cut, to where the moved lines
//! cross; curves that run on smoothly stay joined where they were; a free end moves square to its
//! curve. Every end therefore moves in a straight line and every radius changes evenly, which is
//! what makes the first height at which two walls touch a root of a linear or a quadratic
//! equation: chains clear of themselves and each other at the start can only first touch where an
//! end reaches another wall, or where an arc comes to touch a line or another arc.

use std::f64::consts::TAU;

use cad_values::{Plane, Seg2, Vec2, Vec3};

use crate::loop_corner::circles_cross;
use crate::prelude::*;
use crate::profile::ArcMap;

/// The sine of the most two curves may turn at their joint and still run on smoothly.
const SMOOTH: f64 = 1e-6;
/// How far apart (mm) the far ends of two walls that run on smoothly may lie.
const JOINT_GAP: f64 = 1e-5;
/// Walls closer than this (mm) touch.
const TOUCH: f64 = 1e-7;
/// A line shorter than this (mm), or an arc of a smaller radius, has closed.
const CLOSED: f64 = 1e-6;

/// Which way an open chain of curves bends: 1 to its left, -1 to its right, 0 where it is
/// straight. It bends to the side it goes round the area between itself and the line back from
/// its end to its start on: a U to its inside.
#[must_use]
pub fn bend(chain: &[Seg2]) -> f64 {
    let Some(first) = chain.first() else {
        return 0.0;
    };
    let length: f64 = chain.iter().map(Seg2::length).sum();
    // Summed about the chain's first point, not the sketch origin: far from the origin each
    // term about it is the distance squared, whose rounding swamps a straight chain's zero
    // area and gave it a side. About that point an open chain's closing term is zero.
    let o = first.start();
    let area: f64 = chain
        .iter()
        .map(|s| s.mapped(|p| p - o, ArcMap::turn(0.0, false)).area_term())
        .sum();
    if area.abs() > 1e-9 * length * length {
        area.signum()
    } else {
        0.0
    }
}

/// One wall of a leaning chain, in the coordinates of the chain's plane. Each pair is at the
/// start and at the far end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeaningWall {
    /// A line's: flat.
    Flat {
        /// Where the line starts.
        from: [Vec2; 2],
        /// Where it ends.
        to: [Vec2; 2],
    },
    /// An arc's: a piece of a cone.
    Round {
        /// The arc's centre.
        center: Vec2,
        /// Its radius.
        radius: [f64; 2],
        /// The angle it starts at.
        start: f64,
        /// How far it turns (negative: clockwise).
        sweep: f64,
    },
}

/// Why a chain has no leaning walls. The points are in the coordinates of the chain's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeanRefused {
    /// No curves, a line of no length, or a number that is not finite.
    Invalid,
    /// The curve that starts here is neither a line nor an arc.
    FreeForm(Vec2),
    /// An arc meets its neighbour here at a corner: their walls would meet along a conic.
    ArcCorner(Vec2),
    /// The walls part at this corner, and it was to be closed by a round.
    RoundCorner(Vec2),
    /// The chain turns straight back on itself here.
    TurnsBack(Vec2),
    /// A wall is used up before the far end.
    WallCloses {
        /// Where, seen along the plane's normal.
        at: Vec2,
        /// The part of the way up.
        part: f64,
    },
    /// Two walls touch or cross.
    WallsCross {
        /// Where, seen along the plane's normal.
        at: Vec2,
        /// The part of the way up.
        part: f64,
    },
}

/// An end of a wall: where it starts, how far it has moved at the far end, and the curve's
/// direction there.
#[derive(Clone, Copy)]
struct End {
    at: Vec2,
    run: Vec2,
    dir: Vec2,
}

impl End {
    fn after(&self, part: f64) -> Vec2 {
        self.at + self.run * part
    }
}

/// An arc whose radius changes by `grow` over the way up.
#[derive(Clone, Copy)]
struct Turning {
    center: Vec2,
    radius: f64,
    grow: f64,
    start: f64,
    sweep: f64,
}

impl Turning {
    fn radius_after(&self, part: f64) -> f64 {
        self.radius + self.grow * part
    }

    /// Whether the arc passes the direction `v` from its centre, `radius` its radius there.
    fn passes(&self, v: Vec2, radius: f64) -> bool {
        let turned = ((v.angle() - self.start) * self.sweep.signum()).rem_euclid(TAU);
        let slack = TOUCH / radius.max(TOUCH);
        turned <= self.sweep.abs() + slack || turned >= TAU - slack
    }
}

/// One curve of the chain as it moves: a line where it does not turn.
#[derive(Clone, Copy)]
struct Moving {
    ends: [End; 2],
    arc: Option<Turning>,
}

fn right(t: Vec2) -> Vec2 {
    Vec2::new(t.y, -t.x)
}

/// `s` moving `run` to its right with both ends free.
fn moving(s: &Seg2, run: f64) -> Result<Moving, LeanRefused> {
    let end = |at: Vec2, dir: Vec2| End {
        at,
        run: right(dir) * run,
        dir,
    };
    match *s {
        Seg2::Line { a, b } => {
            let dir = (b - a).normalized().ok_or(LeanRefused::Invalid)?;
            Ok(Moving {
                ends: [end(a, dir), end(b, dir)],
                arc: None,
            })
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let sound = center.is_finite() && radius.is_finite() && start.is_finite();
            if !(sound && sweep.is_finite() && radius > 0.0 && sweep != 0.0) {
                return Err(LeanRefused::Invalid);
            }
            Ok(Moving {
                ends: [
                    end(s.start(), s.start_tangent()),
                    end(s.end(), s.end_tangent()),
                ],
                arc: Some(Turning {
                    center,
                    radius,
                    // The centre is on the left of a counter-clockwise arc.
                    grow: run * sweep.signum(),
                    start,
                    sweep,
                }),
            })
        }
        _ => Err(LeanRefused::FreeForm(s.start())),
    }
}

/// Moves the end of `a` and the start of `b`, which meet there, to where the two moved curves
/// meet. With `mitred` unset a corner the walls part at is refused.
fn join(a: &mut Moving, b: &mut Moving, run: f64, mitred: bool) -> Result<(), LeanRefused> {
    let ([_, last], [first, _]) = (&mut a.ends, &mut b.ends);
    let corner = first.at;
    let (turn, on) = (last.dir.cross(first.dir), last.dir.dot(first.dir));
    if !(turn.is_finite() && on.is_finite()) {
        return Err(LeanRefused::Invalid);
    }
    let smooth = on > 0.0 && turn.abs() <= SMOOTH.min(JOINT_GAP / run.abs());
    if smooth {
        return Ok(());
    }
    if a.arc.is_some() || b.arc.is_some() {
        return Err(LeanRefused::ArcCorner(corner));
    }
    if 1.0 + on <= 1e-9 {
        return Err(LeanRefused::TurnsBack(corner));
    }
    // Moved to the right, the lines part at a left turn.
    if !mitred && turn * run > 0.0 {
        return Err(LeanRefused::RoundCorner(corner));
    }
    // The corner goes where both moved lines pass: `run` to the right of each.
    let to = (right(last.dir) + right(first.dir)) * (run / (1.0 + on));
    last.run = to;
    first.run = to;
    Ok(())
}

/// The first part of the way up at which every one of `amounts` (each its value at the start and
/// its change over the way up) is at least 0, to within [`TOUCH`].
fn first_within(amounts: &[[f64; 2]]) -> Option<f64> {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for &[from, change] in amounts {
        if change == 0.0 {
            if from < -TOUCH {
                return None;
            }
            continue;
        }
        let at = (-TOUCH - from) / change;
        if change > 0.0 {
            lo = lo.max(at);
        } else {
            hi = hi.min(at);
        }
    }
    (lo <= hi).then_some(lo)
}

/// The first part of the way up at which `gap` is 0 while every one of `amounts` is at least 0
/// (each its value at the start and its change over the way up), to within [`TOUCH`].
fn first_touch(gap: [f64; 2], amounts: &[[f64; 2]]) -> Option<f64> {
    let [from, change] = gap;
    let near = |part: f64| (from + change * part).abs() <= TOUCH;
    if near(0.0) && near(1.0) {
        return first_within(amounts);
    }
    [0.0, 1.0, -from / change]
        .into_iter()
        .filter(|part| (0.0..=1.0).contains(part) && near(*part))
        .filter(|part| amounts.iter().all(|[a, b]| a + b * part >= -TOUCH))
        .min_by(f64::total_cmp)
}

/// How far along a moving line a moving point lies past its start, and short of its end.
fn along(line: &Moving, at: Vec2, run: Vec2) -> [[f64; 2]; 2] {
    let [a, b] = &line.ends;
    [
        [a.dir.dot(at - a.at), a.dir.dot(run - a.run)],
        [a.dir.dot(b.at - at), a.dir.dot(b.run - run)],
    ]
}

/// The first part of the way up at which `end` lies on `wall`.
fn end_reaches(end: &End, wall: &Moving) -> Option<f64> {
    let Some(arc) = wall.arc else {
        let [a, _] = &wall.ends;
        let gap = [a.dir.cross(end.at - a.at), a.dir.cross(end.run - a.run)];
        return first_touch(gap, &along(wall, end.at, end.run));
    };
    // |w + u f| = radius + grow f.
    let (w, u) = (end.at - arc.center, end.run);
    let square = u.len2() - arc.grow * arc.grow;
    let half = w.dot(u) - arc.radius * arc.grow;
    let rest = w.len2() - arc.radius * arc.radius;
    // An end that only grazes the circle has no root by a rounding.
    let root = (half * half - square * rest).max(0.0).sqrt();
    let q = -(half + if half < 0.0 { -root } else { root });
    [0.0, 1.0, q / square, rest / q]
        .into_iter()
        .filter(|part| (0.0..=1.0).contains(part))
        .filter(|part| {
            let (v, radius) = (w + u * *part, arc.radius_after(*part));
            (v.len() - radius).abs() <= TOUCH && arc.passes(v, radius)
        })
        .min_by(f64::total_cmp)
}

/// The first part of the way up at which an arc touches a line, and where.
fn arc_touches_line(arc: &Turning, line: &Moving) -> Option<(f64, Vec2)> {
    let [a, _] = &line.ends;
    // How far the centre lies to the line's left.
    let off = [a.dir.cross(arc.center - a.at), -a.dir.cross(a.run)];
    let foot = along(line, arc.center, Vec2::ZERO);
    [1.0, -1.0]
        .into_iter()
        .filter_map(|side| {
            let gap = [side * arc.radius - off[0], side * arc.grow - off[1]];
            let part = first_touch(gap, &foot)?;
            let (to, radius) = (a.dir.perp() * -side, arc.radius_after(part));
            arc.passes(to, radius)
                .then(|| (part, arc.center + to * radius))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
}

/// The first part of the way up at which two arcs touch, and where.
fn arcs_touch(a: &Turning, b: &Turning) -> Option<(f64, Vec2)> {
    let apart = a.center.dist(b.center);
    let to = (b.center - a.center).normalized()?;
    // Side by side, `b` inside `a`, and `a` inside `b`: how far from touching, and the way to
    // the touch from each centre.
    [
        (
            [a.radius + b.radius - apart, a.grow + b.grow],
            [to, to * -1.0],
        ),
        ([a.radius - b.radius - apart, a.grow - b.grow], [to, to]),
        (
            [b.radius - a.radius - apart, b.grow - a.grow],
            [to * -1.0, to * -1.0],
        ),
    ]
    .into_iter()
    .filter_map(|(gap, [from_a, from_b])| {
        let part = first_touch(gap, &[])?;
        let (ra, rb) = (a.radius_after(part), b.radius_after(part));
        (a.passes(from_a, ra) && b.passes(from_b, rb)).then(|| (part, a.center + from_a * ra))
    })
    .min_by(|x, y| x.0.total_cmp(&y.0))
}

/// Where two curves of the chain cross as drawn.
fn drawn_across(a: &Moving, b: &Moving) -> Option<Vec2> {
    let on_line = |line: &Moving, p: Vec2| {
        along(line, p, Vec2::ZERO)
            .iter()
            .all(|[from, _]| *from >= -TOUCH)
    };
    match (&a.arc, &b.arc) {
        (None, None) => {
            let ([a0, a1], [b0, b1]) = (&a.ends, &b.ends);
            crate::label_place::segments_meet(a0.at, a1.at, b0.at, b1.at).then_some(b0.at)
        }
        (Some(arc), None) | (None, Some(arc)) => {
            let line = if a.arc.is_none() { a } else { b };
            let [l, _] = &line.ends;
            crate::sketch::line_meets_circle(l.at, l.dir, arc.center, arc.radius)?
                .into_iter()
                .find(|p| on_line(line, *p) && arc.passes(*p - arc.center, arc.radius))
        }
        (Some(c), Some(d)) => {
            let side = (d.center - c.center).normalized()?.perp() * c.radius;
            [c.center + side, c.center - side]
                .into_iter()
                .filter_map(|near| circles_cross(c.center, c.radius, d.center, d.radius, 0.0, near))
                .find(|p| c.passes(*p - c.center, c.radius) && d.passes(*p - d.center, d.radius))
        }
    }
}

/// [`leaning_chains`] for one chain.
///
/// # Errors
/// As [`leaning_chains`].
pub fn leaning_walls(
    chain: &[Seg2],
    run: f64,
    mitred: bool,
) -> Result<Vec<LeaningWall>, LeanRefused> {
    leaning_chains(&[(chain, run)], mitred)
}

/// The walls that stand on open chains of lines and arcs (each curve starting where the one before
/// ends) and lean by the far end the given run to their chain's right (to its left when negative):
/// one a curve, in order, chain after chain. A corner between two lines is closed by running both
/// on to where they cross; with `mitred` unset one that would need that is refused.
///
/// # Errors
/// [`LeanRefused`]: a curve or a corner this does not build, or walls, of one chain or of two,
/// that are used up or touch each other before the far end; of several such heights, the lowest.
pub fn leaning_chains(
    chains: &[(&[Seg2], f64)],
    mitred: bool,
) -> Result<Vec<LeaningWall>, LeanRefused> {
    let mut walls: Vec<Moving> = Vec::new();
    // Which chain each wall is of.
    let mut of: Vec<usize> = Vec::new();
    for (k, (chain, run)) in chains.iter().enumerate() {
        if chain.is_empty() || !run.is_finite() {
            return Err(LeanRefused::Invalid);
        }
        for s in *chain {
            let mut next = moving(s, *run)?;
            if of.last() == Some(&k)
                && let Some(before) = walls.last_mut()
            {
                join(before, &mut next, *run, mitred)?;
            }
            walls.push(next);
            of.push(k);
        }
    }
    // Whether wall `j` runs on from wall `i`.
    let runs_on = |i: usize, j: usize| j == i + 1 && of.get(i) == of.get(j);
    let mut lowest: Option<(f64, LeanRefused)> = None;
    let mut note = |part: f64, why: LeanRefused| {
        if lowest.is_none_or(|(least, _)| part < least) {
            lowest = Some((part, why));
        }
    };
    for wall in &walls {
        let [a, b] = &wall.ends;
        let (size, change) = match &wall.arc {
            Some(arc) => (arc.radius, arc.grow),
            None => (a.dir.dot(b.at - a.at), a.dir.dot(b.run - a.run)),
        };
        if size + change <= CLOSED {
            let part = if change < 0.0 {
                ((CLOSED - size) / change).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let at = a.after(part);
            note(part, LeanRefused::WallCloses { at, part });
        }
    }
    for (i, a) in walls.iter().enumerate() {
        for (j, b) in walls.iter().enumerate() {
            let [first, last] = &a.ends;
            // An end shared with the wall beside it is where the two are joined.
            for (end, shared) in [(first, runs_on(j, i)), (last, runs_on(i, j))] {
                if i != j
                    && !shared
                    && let Some(part) = end_reaches(end, b)
                {
                    let at = end.after(part);
                    note(part, LeanRefused::WallsCross { at, part });
                }
            }
            if j <= i || runs_on(i, j) {
                continue;
            }
            if let Some(at) = drawn_across(a, b) {
                note(0.0, LeanRefused::WallsCross { at, part: 0.0 });
            }
            let touch = match (&a.arc, &b.arc) {
                (Some(c), Some(d)) => arcs_touch(c, d),
                (Some(c), None) => arc_touches_line(c, b),
                (None, Some(d)) => arc_touches_line(d, a),
                (None, None) => None,
            };
            if let Some((part, at)) = touch {
                note(part, LeanRefused::WallsCross { at, part });
            }
        }
    }
    if let Some((_, why)) = lowest {
        return Err(why);
    }
    Ok(walls
        .iter()
        .map(|wall| {
            let [a, b] = &wall.ends;
            match &wall.arc {
                None => LeaningWall::Flat {
                    from: [a.at, a.after(1.0)],
                    to: [b.at, b.after(1.0)],
                },
                Some(arc) => LeaningWall::Round {
                    center: arc.center,
                    radius: [arc.radius, arc.radius_after(1.0)],
                    start: arc.start,
                    sweep: arc.sweep,
                },
            }
        })
        .collect())
}

/// A wall of a leaning chain in space, as a sheet builder makes it. Either way it faces to the
/// right of the chain, as the walls of a straight extrusion of the chain do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlacedWall {
    /// The four-sided face with these corners, counter-clockwise, on this plane, whose normal is
    /// the way it faces.
    Flat {
        /// The face's plane.
        plane: Plane,
        /// Its corners on the plane.
        corners: [Vec2; 4],
    },
    /// The face a line sweeps as it turns.
    Turned {
        /// The plane the line starts on, which holds the axis.
        plane: Plane,
        /// The line, on that plane, run so that its direction crossed with the plane's normal is
        /// the way the face faces.
        line: [Vec2; 2],
        /// The axis' unit direction, through the plane's origin.
        axis: Vec3,
        /// How far it turns, right-handed about the axis (above 0).
        angle: f64,
    },
}

impl LeaningWall {
    /// The wall of a chain on `base` that rises `height` along its normal (falls, when negative).
    /// `None` for a wall of no size.
    #[must_use]
    pub fn placed(&self, base: &Plane, height: f64) -> Option<PlacedWall> {
        let up = base.normal();
        match *self {
            LeaningWall::Flat { from, to } => {
                let dir = (to[0] - from[0]).normalized()?;
                let across = right(dir);
                let lean = across.dot(from[1] - from[0]);
                let slope = up * height + base.dir_to_world(across * lean);
                // The face's own y always goes up, so that its normal is to the line's right.
                let way = height.signum();
                let tall = slope.len() * way;
                let along = |p: Vec2| dir.dot(p - from[0]);
                let corners = [
                    Vec2::ZERO,
                    Vec2::new(along(to[0]), 0.0),
                    Vec2::new(along(to[1]), tall),
                    Vec2::new(along(from[1]), tall),
                ];
                let plane = Plane {
                    origin: base.to_world(from[0]),
                    x: base.dir_to_world(dir),
                    y: slope.normalized()? * way,
                };
                let corners = if way < 0.0 {
                    let [a, b, c, d] = corners;
                    [a, d, c, b]
                } else {
                    corners
                };
                Some(PlacedWall::Flat { plane, corners })
            }
            LeaningWall::Round {
                center,
                radius,
                start,
                sweep,
            } => {
                let near = Vec2::new(radius[0], 0.0);
                let far = Vec2::new(radius[1], height);
                let plane = Plane {
                    origin: base.to_world(center),
                    x: base.dir_to_world(Vec2::from_angle(start)),
                    y: up,
                };
                let line = if (height > 0.0) == (sweep > 0.0) {
                    [near, far]
                } else {
                    [far, near]
                };
                Some(PlacedWall::Turned {
                    plane,
                    line,
                    axis: up * sweep.signum(),
                    angle: sweep.abs(),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn lines(points: &[(f64, f64)]) -> Vec<Seg2> {
        points
            .windows(2)
            .map(|w| Seg2::Line {
                a: Vec2::new(w[0].0, w[0].1),
                b: Vec2::new(w[1].0, w[1].1),
            })
            .collect()
    }

    fn arc(center: (f64, f64), radius: f64, start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: Vec2::new(center.0, center.1),
            radius,
            start,
            sweep,
        }
    }

    fn close(p: Vec2, x: f64, y: f64) -> bool {
        p.dist(Vec2::new(x, y)) < 1e-9
    }

    /// The refusal's kind, its place and the part of the way up.
    fn event(r: Result<Vec<LeaningWall>, LeanRefused>) -> (&'static str, Vec2, f64) {
        match r.unwrap_err() {
            LeanRefused::WallCloses { at, part } => ("closes", at, part),
            LeanRefused::WallsCross { at, part } => ("cross", at, part),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_chain_bends_to_the_side_it_goes_round() {
        let l = lines(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        assert_eq!(bend(&l), 1.0);
        assert_eq!(
            bend(&lines(&[(10.0, 10.0), (10.0, 0.0), (0.0, 0.0)])),
            -1.0,
            "drawn the other way"
        );
        assert_eq!(bend(&lines(&[(5.0, 5.0), (9.0, 8.0)])), 0.0);
        assert_eq!(bend(&[arc((0.0, 0.0), 5.0, 0.0, -1.0)]), -1.0);
        assert_eq!(bend(&[]), 0.0);
    }

    /// An L of two 10 mm lines leaning 2 to its right, away from its inside: the corner (10, 0)
    /// goes to (12, -2), the free ends move square to their lines.
    #[test]
    fn a_corner_goes_to_where_the_moved_lines_cross() {
        let l = lines(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        let walls = leaning_walls(&l, 2.0, true).unwrap();
        let [
            LeaningWall::Flat { from: a, to: b },
            LeaningWall::Flat { from: c, to: d },
        ] = walls[..]
        else {
            panic!("{walls:?}")
        };
        assert!(close(a[1], 0.0, -2.0) && close(b[1], 12.0, -2.0));
        assert!(close(c[1], 12.0, -2.0) && close(d[1], 12.0, 10.0));
        // Leaning in, both are cut at (8, 2).
        let walls = leaning_walls(&l, -2.0, true).unwrap();
        let LeaningWall::Flat { from, to } = walls[0] else {
            panic!("{walls:?}")
        };
        assert!(close(from[1], 0.0, 2.0) && close(to[1], 8.0, 2.0));
        // A round is wanted only where the walls part.
        assert_eq!(
            leaning_walls(&l, 2.0, false),
            Err(LeanRefused::RoundCorner(Vec2::new(10.0, 0.0)))
        );
        assert!(leaning_walls(&l, -2.0, false).is_ok());
    }

    /// A counter-clockwise arc has its centre on the left, so it grows as it leans to its right;
    /// a line it runs on into smoothly keeps meeting it.
    #[test]
    fn an_arc_keeps_its_centre_and_its_smooth_neighbours() {
        let chain = [
            Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(20.0, 0.0),
            },
            arc((20.0, 10.0), 10.0, -FRAC_PI_2, FRAC_PI_2),
            Seg2::Line {
                a: Vec2::new(30.0, 10.0),
                b: Vec2::new(30.0, 30.0),
            },
        ];
        let walls = leaning_walls(&chain, 3.0, true).unwrap();
        let [
            LeaningWall::Flat { to, .. },
            LeaningWall::Round { center, radius, .. },
            LeaningWall::Flat { from, .. },
        ] = walls[..]
        else {
            panic!("{walls:?}")
        };
        assert!(close(to[1], 20.0, -3.0) && close(from[1], 33.0, 10.0));
        assert!(close(center, 20.0, 10.0));
        assert_eq!(radius, [10.0, 13.0]);
        // Leaning in by 12, the arc is used up at 10 of 12.
        let (what, _, part) = event(leaning_walls(&chain, -12.0, true));
        assert!(
            what == "closes" && (part - 10.0 / 12.0).abs() < 1e-6,
            "{part}"
        );
    }

    /// What it does not build: a spline, a corner beside an arc, a chain that turns straight back.
    #[test]
    fn curves_and_corners_it_does_not_build_are_named() {
        let p = Vec2::new(10.0, 0.0);
        let line = lines(&[(0.0, 0.0), (10.0, 0.0)])[0];
        let cubic = Seg2::Cubic {
            p0: p,
            p1: Vec2::new(12.0, 0.0),
            p2: Vec2::new(14.0, 1.0),
            p3: Vec2::new(15.0, 3.0),
        };
        assert_eq!(
            leaning_walls(&[line, cubic], 1.0, true),
            Err(LeanRefused::FreeForm(p))
        );
        // From (10, 0) round (20, 0), leaving straight down.
        let bow = arc((20.0, 0.0), 10.0, PI, FRAC_PI_2);
        let Err(LeanRefused::ArcCorner(at)) = leaning_walls(&[line, bow], 1.0, true) else {
            panic!("an arc at a corner")
        };
        assert!(close(at, 10.0, 0.0));
        let back = lines(&[(0.0, 0.0), (10.0, 0.0), (5.0, 0.0)]);
        assert_eq!(
            leaning_walls(&back, 1.0, true),
            Err(LeanRefused::TurnsBack(p))
        );
        assert_eq!(leaning_walls(&[], 1.0, true), Err(LeanRefused::Invalid));
        assert_eq!(
            leaning_walls(&[line], f64::NAN, true),
            Err(LeanRefused::Invalid)
        );
    }

    /// A 20 wide U leaning in: its bottom is 20 - 2 r long, so it is used up at r = 10 of 15.
    #[test]
    fn a_wall_used_up_before_the_far_end_is_refused_at_that_height() {
        let u = lines(&[(0.0, 40.0), (0.0, 0.0), (20.0, 0.0), (20.0, 40.0)]);
        let (what, at, part) = event(leaning_walls(&u, -15.0, true));
        assert!(
            what == "closes" && (part - 10.0 / 15.0).abs() < 1e-6,
            "{part}"
        );
        assert!(at.dist(Vec2::new(10.0, 10.0)) < 1e-5, "{at:?}");
        assert!(leaning_walls(&u, -9.0, true).is_ok());
        assert!(leaning_walls(&u, 15.0, true).is_ok(), "leaning out");
    }

    /// A hook whose free end hangs 10 over its bottom line: leaning in, the end stays at that
    /// height and moves right as the bottom rises, and they meet at (20, 10) after 10.
    #[test]
    fn an_end_that_reaches_another_wall_is_refused_at_that_height() {
        let hook = lines(&[
            (0.0, 0.0),
            (60.0, 0.0),
            (60.0, 60.0),
            (10.0, 60.0),
            (10.0, 10.0),
        ]);
        let (what, at, part) = event(leaning_walls(&hook, -12.0, true));
        assert!(
            what == "cross" && (part - 10.0 / 12.0).abs() < 1e-6,
            "{part}"
        );
        assert!(at.dist(Vec2::new(20.0, 10.0)) < 1e-5, "{at:?}");
        // Past each other by the far end is still refused, and short of the meeting it builds.
        assert_eq!(event(leaning_walls(&hook, -20.0, true)).0, "cross");
        assert!(leaning_walls(&hook, -9.9, true).is_ok());
        assert!(leaning_walls(&hook, 12.0, true).is_ok(), "leaning out");
    }

    /// An arc and a line of one chain that come to touch between their ends. The arc (radius 10
    /// about the origin, the upper half from (10, 0) to (-10, 0)) runs down to y = -30, across to
    /// x = -40, up to y = 20 and back over the arc along y = 20. Its last line moves down as the
    /// arc grows, so they touch at (0, 15) after 5.
    #[test]
    fn an_arc_that_comes_to_touch_a_line_is_refused_at_that_height() {
        let mut chain = vec![arc((0.0, 0.0), 10.0, 0.0, PI)];
        chain.extend(lines(&[
            (-10.0, 0.0),
            (-10.0, -30.0),
            (-40.0, -30.0),
            (-40.0, 20.0),
            (30.0, 20.0),
        ]));
        let (what, at, part) = event(leaning_walls(&chain, 8.0, true));
        assert!(
            what == "cross" && (part - 5.0 / 8.0).abs() < 1e-6,
            "{part} {at:?}"
        );
        assert!(at.dist(Vec2::new(0.0, 15.0)) < 1e-5, "{at:?}");
        assert!(leaning_walls(&chain, 4.9, true).is_ok());
        assert!(leaning_walls(&chain, -4.0, true).is_ok(), "away");
    }

    /// Two lines of two chains, 10 apart and drawn opposite ways, each leaning to its right: toward
    /// each other they meet halfway, 5 of 8 up; away from each other, or both the same way, never.
    #[test]
    fn walls_of_two_chains_that_meet_are_refused_at_that_height() {
        let low = lines(&[(20.0, 0.0), (0.0, 0.0)]);
        let high = lines(&[(5.0, 10.0), (30.0, 10.0)]);
        let lean =
            |a: f64, b: f64| leaning_chains(&[(low.as_slice(), a), (high.as_slice(), b)], true);
        let (what, at, part) = event(lean(8.0, 8.0));
        assert!(what == "cross" && (part - 5.0 / 8.0).abs() < 1e-6, "{part}");
        assert!((at.y - 5.0).abs() < 1e-6, "{at:?}");
        assert_eq!(lean(4.9, 4.9).unwrap().len(), 2);
        assert!(lean(-8.0, -8.0).is_ok() && lean(8.0, -8.0).is_ok());
        // Two chains that cross as drawn: their walls cross from the start.
        let across = lines(&[(10.0, -5.0), (10.0, 5.0)]);
        let (what, _, part) = event(leaning_chains(
            &[(low.as_slice(), 1.0), (across.as_slice(), 1.0)],
            true,
        ));
        assert_eq!((what, part), ("cross", 0.0));
    }

    /// Curves that cross as drawn have walls that cross from the start.
    #[test]
    fn a_chain_that_crosses_itself_is_refused_at_the_start() {
        let loop_back = lines(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, -10.0)]);
        let (what, _, part) = event(leaning_walls(&loop_back, 0.5, true));
        assert_eq!((what, part), ("cross", 0.0));
    }

    /// Each wall faces to the right of the chain, going up and going down: the line along +x to
    /// -y, the counter-clockwise arc away from its centre.
    #[test]
    fn placed_walls_face_to_the_right_of_the_chain() {
        let line = lines(&[(0.0, 0.0), (10.0, 0.0)]);
        let bow = [arc((0.0, 0.0), 10.0, 0.0, 1.0)];
        for height in [5.0, -5.0] {
            let flat = leaning_walls(&line, 2.0, true).unwrap()[0].placed(&Plane::XY, height);
            let Some(PlacedWall::Flat { plane, corners }) = flat else {
                panic!("{flat:?}")
            };
            assert!(plane.normal().y < -0.9, "{height}: {plane:?}");
            let far = corners.map(|c| plane.to_world(c));
            assert!(
                far.iter()
                    .any(|p| p.dist(Vec3::new(10.0, -2.0, height)) < 1e-9)
            );
            assert!(
                far.iter()
                    .any(|p| p.dist(Vec3::new(0.0, -2.0, height)) < 1e-9)
            );
            // Counter-clockwise on its plane.
            let [a, b, c, _] = corners;
            assert!((b - a).cross(c - b) > 0.0, "{corners:?}");

            let round = leaning_walls(&bow, 2.0, true).unwrap()[0].placed(&Plane::XY, height);
            let Some(PlacedWall::Turned { plane, line, .. }) = round else {
                panic!("{round:?}")
            };
            let run = plane.dir_to_world(line[1] - line[0]);
            assert!(run.cross(plane.normal()).x > 0.0, "{height}: {line:?}");
        }
    }
}
