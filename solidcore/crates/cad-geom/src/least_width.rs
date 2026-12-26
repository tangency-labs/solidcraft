//! The least width of a set of points: how close together two parallel planes with every point
//! between them can be, when the planes may face any way, may only turn about an axis, or can't
//! turn at all.
//!
//! A best-fit plane doesn't give it: the plane that keeps the squares of the distances least isn't
//! the one that keeps the largest distance least. Nor does a search that stops where every small
//! turn makes it wider, since the least width can lie at another turn. So the answer comes with its
//! proof. A few of the points are chosen, and their own least width is worked out over **every** way
//! the planes can face: one where the few touch the planes at as many points as fix it. The planes
//! can't be closer for all the points than for some of them, so that is a bound from below. The
//! width of all the points, facing that way, is one from above. While the two differ, the points
//! that stick out farthest join the few.

use crate::vector::{add, cross, dot, length, scaled, sub, unit, unit_ortho_vectors};

/// The most points chosen. A flat face's points settle with far fewer; a set made to need more
/// gives the two bounds as they stand, so no input takes long.
const MOST_CHOSEN: usize = 48;

/// Which ways the two planes may face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Facing {
    /// Any way.
    Any,
    /// At the angle to this axis they are given at, turning about it.
    About([f64; 3]),
    /// Only the way they are given.
    Held,
}

/// Two parallel planes with every point between them or on them ([`least_width`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeastWidth {
    /// The distance between the planes.
    pub width: f64,
    /// No two planes that may face as asked are closer together than this. It is `width` less at
    /// most the accuracy asked for, unless the points needed more steps than the search takes.
    pub at_least: f64,
    /// The planes' unit normal, on the side of the one given.
    pub normal: [f64; 3],
    /// The point halfway between the planes that is square above or below the origin given.
    pub middle: [f64; 3],
}

/// Why [`least_width`] has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWidth {
    /// No points, or a number that isn't finite.
    NoPoints,
    /// The normal or the axis has no direction.
    NoDirection,
    /// The points lie on one line, so planes facing many ways hold them all.
    OnOneLine,
    /// `stopped` said so.
    Stopped,
}

/// How far a set of points reaches along a direction, and which of them reach farthest.
#[derive(Clone, Copy)]
struct Reaches {
    near: f64,
    far: f64,
    at: [usize; 2],
}

/// The least width of `points`, for planes that face `normal` or may turn from it as `facing` says,
/// to within `accuracy`. `origin` is a point near them, which the numbers are worked out from.
/// `stopped` is asked before each step.
///
/// # Errors
/// [`NoWidth`].
pub fn least_width(
    points: &[[f64; 3]],
    origin: [f64; 3],
    normal: [f64; 3],
    facing: Facing,
    accuracy: f64,
    stopped: impl Fn() -> bool,
) -> Result<LeastWidth, NoWidth> {
    let points: Vec<[f64; 3]> = points.iter().map(|&p| sub(p, origin)).collect();
    let [normal, u, v] = unit_ortho_vectors(normal, None).map_err(|_| NoWidth::NoDirection)?;
    let turn = match facing {
        Facing::About(axis) => Turn::new(normal, axis)?,
        Facing::Any | Facing::Held => None,
    };
    let first = reaches(&points, normal).ok_or(NoWidth::NoPoints)?;
    let found = |r: &Reaches, normal: [f64; 3], at_least: f64| LeastWidth {
        width: r.far - r.near,
        at_least,
        normal,
        middle: add(origin, scaled(normal, (r.near + r.far) / 2.0)),
    };
    if facing == Facing::Held || (matches!(facing, Facing::About(_)) && turn.is_none()) {
        return Ok(found(&first, normal, first.far - first.near));
    }

    // Start with the points that reach farthest along the normal and eight ways across it.
    let mut chosen: Vec<usize> = Vec::with_capacity(MOST_CHOSEN + 2);
    for across in [normal, u, v, add(u, v), sub(u, v)] {
        choose(
            &mut chosen,
            reaches(&points, across).ok_or(NoWidth::NoPoints)?,
        );
    }
    let mut best = found(&first, normal, 0.0);
    loop {
        if stopped() {
            return Err(NoWidth::Stopped);
        }
        let few: Vec<[f64; 3]> = chosen
            .iter()
            .filter_map(|&i| points.get(i).copied())
            .collect();
        let (at_least, facing) = match &turn {
            Some(turn) => turn.least_of_few(&few, normal),
            None => match least_of_few(&few) {
                Some(least) => least,
                // The few are on one line: the point farthest from it settles whether all are.
                None => match farthest_off_line(&points, &few) {
                    Some(i) if !chosen.contains(&i) => {
                        chosen.push(i);
                        continue;
                    }
                    _ => return Err(NoWidth::OnOneLine),
                },
            },
        };
        let facing = if dot(facing, normal) < 0.0 {
            scaled(facing, -1.0)
        } else {
            facing
        };
        let all = reaches(&points, facing).ok_or(NoWidth::NoPoints)?;
        // Each step has every point of the last one, so its bound is never lower but for rounding.
        let proven = best.at_least.max(at_least);
        if all.far - all.near < best.width {
            best = found(&all, facing, proven);
        }
        best.at_least = proven.min(best.width);
        if best.width - best.at_least <= accuracy
            || chosen.len() >= MOST_CHOSEN
            || !choose(&mut chosen, all)
        {
            return Ok(best);
        }
    }
}

/// `direction` turned as little as possible to be square to `axis`; `None` when it runs along it.
#[must_use]
pub fn square_to(direction: [f64; 3], axis: [f64; 3]) -> Option<[f64; 3]> {
    let axis = unit(axis)?;
    unit(sub(direction, scaled(axis, dot(direction, axis))))
}

/// Adds the two points of `r` to `chosen`: whether one of them is new.
fn choose(chosen: &mut Vec<usize>, r: Reaches) -> bool {
    let before = chosen.len();
    for i in r.at {
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    chosen.len() > before
}

/// How far `points` reach along `direction`; `None` for no points or a number that isn't finite.
fn reaches(points: &[[f64; 3]], direction: [f64; 3]) -> Option<Reaches> {
    let mut r = Reaches {
        near: f64::INFINITY,
        far: f64::NEG_INFINITY,
        at: [0, 0],
    };
    for (i, &p) in points.iter().enumerate() {
        let level = dot(p, direction);
        if !level.is_finite() {
            return None;
        }
        if level < r.near {
            (r.near, r.at[0]) = (level, i);
        }
        if level > r.far {
            (r.far, r.at[1]) = (level, i);
        }
    }
    (r.near <= r.far).then_some(r)
}

/// The width of `points` along `direction` where it is less than `limit`.
fn width_below(points: &[[f64; 3]], direction: [f64; 3], limit: f64) -> Option<f64> {
    let (mut near, mut far) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in points {
        let level = dot(p, direction);
        (near, far) = (near.min(level), far.max(level));
        if far - near >= limit {
            return None;
        }
    }
    (far >= near).then_some(far - near)
}

/// The one of `points` farthest from the line the points `on` lie on; `None` when those are all one
/// point.
fn farthest_off_line(points: &[[f64; 3]], on: &[[f64; 3]]) -> Option<usize> {
    let longest = |a: &[f64; 3], b: &[f64; 3]| length(*a).total_cmp(&length(*b));
    let (from, along) = (*on.first()?, lines_between(on).into_iter().max_by(longest)?);
    let along = unit(along)?;
    let off = |p: &[f64; 3]| length(cross(sub(*p, from), along));
    let farther = |a: &(usize, f64), b: &(usize, f64)| a.1.total_cmp(&b.1);
    points
        .iter()
        .map(off)
        .enumerate()
        .max_by(farther)
        .map(|(i, _)| i)
}

/// The lines from each point to each later one.
fn lines_between(points: &[[f64; 3]]) -> Vec<[f64; 3]> {
    points
        .iter()
        .enumerate()
        .flat_map(|(i, &p)| points.iter().skip(i + 1).map(move |&q| sub(q, p)))
        .collect()
}

/// The least width of a few points over every way two planes can face, and that way. The planes are
/// closest where they can't turn without moving apart: with three points on one and the fourth on
/// the other, or two on each. Either way both hold two lines between points that aren't parallel, so
/// every such pair is tried. `None` when there is none: the points lie on one line.
fn least_of_few(points: &[[f64; 3]]) -> Option<(f64, [f64; 3])> {
    let lines = lines_between(points);
    let mut least = None;
    let mut limit = f64::INFINITY;
    for (i, &a) in lines.iter().enumerate() {
        for &b in lines.iter().skip(i + 1) {
            let square = cross(a, b);
            // Two lines this close to parallel give a direction made of rounding alone.
            if length(square) <= 1e-12 * length(a) * length(b) {
                continue;
            }
            let Some(facing) = unit(scaled(square, 1.0 / length(square))) else {
                continue;
            };
            if let Some(width) = width_below(points, facing, limit) {
                (least, limit) = (Some((width, facing)), width);
            }
        }
    }
    least
}

/// The ways planes face that turn about an axis: `along + across cos t + aside sin t`.
struct Turn {
    along: [f64; 3],
    across: [f64; 3],
    aside: [f64; 3],
}

impl Turn {
    /// The turns of the unit `normal` about `axis`; `None` when it runs along the axis, where a turn
    /// changes nothing.
    fn new(normal: [f64; 3], axis: [f64; 3]) -> Result<Option<Turn>, NoWidth> {
        let axis = unit(axis).ok_or(NoWidth::NoDirection)?;
        let along = scaled(axis, dot(normal, axis));
        let across = sub(normal, along);
        Ok((length(across) > 1e-9).then(|| Turn {
            along,
            across,
            aside: cross(axis, across),
        }))
    }

    /// The least width of a few points over the whole turn, and the way the planes face there;
    /// `normal` where no turn is better. Two of the points are the same height on a plane, or one is
    /// highest above another, wherever the width is least. For each two points those are the turns
    /// where `d . (along + across cos t + aside sin t)`, with `d` from one to the other, is zero and
    /// where it is greatest or least.
    fn least_of_few(&self, points: &[[f64; 3]], normal: [f64; 3]) -> (f64, [f64; 3]) {
        let mut limit = width_below(points, normal, f64::INFINITY).unwrap_or(0.0);
        let mut least = (limit, normal);
        for d in lines_between(points) {
            let (a, b) = (dot(d, self.across), dot(d, self.aside));
            let size = length([a, b, 0.0]);
            if size <= 0.0 {
                continue;
            }
            let (a, b, level) = (a / size, b / size, -dot(d, self.along) / size);
            let rest = crate::vector::non_negative_sqrt(1.0 - level * level);
            let level = level.clamp(-1.0, 1.0);
            for (cos, sin) in [
                (a, b),
                (-a, -b),
                (a * level - b * rest, b * level + a * rest),
                (a * level + b * rest, b * level - a * rest),
            ] {
                let turned = add(scaled(self.across, cos), scaled(self.aside, sin));
                let Some(facing) = unit(add(self.along, turned)) else {
                    continue;
                };
                if let Some(width) = width_below(points, facing, limit) {
                    (least, limit) = ((width, facing), width);
                }
            }
        }
        least
    }
}

#[cfg(test)]
#[path = "least_width_tests.rs"]
mod tests;
