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
//!
//! Two lines between the few can be so close to parallel that only their last digits tell which way
//! a plane along both faces, and that can be the way of the least width. So the few are put on a
//! grid finer than their own rounding, where a cross product is of whole numbers and exact.

use crate::vector::{
    add, cross, dot, length, length_and_unit, scaled, sub, unit, unit_ortho_vectors,
};

/// The most points chosen. A flat face's points settle with far fewer; a set made to need more
/// gives the two bounds as they stand, so no input takes long.
const MOST_CHOSEN: usize = 48;

/// How far rounding can put a width off, as a share of the size of the numbers it is worked out
/// from: the coordinates as given, a point's place from the origin, the way the planes face and the
/// point's place along that are a few operations each, off by half of [`f64::EPSILON`] at most.
const ROUNDING: f64 = 32.0 * f64::EPSILON;

/// How many steps of the grid the largest coordinate of the few is. The lines between them are up
/// to twice that, so a cross product of two is 2^123 at most, within an `i128`.
const GRID: f64 = (1_u64 << 60) as f64;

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
    /// most the accuracy asked for or `rounding`, unless the points needed more steps than the
    /// search takes.
    pub at_least: f64,
    /// How far off rounding can have put `width` and `at_least`, either way.
    pub rounding: f64,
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
/// `stopped` is asked before each step and before an answer that takes none.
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
    let [normal, u, v] = unit_ortho_vectors(normal, None).map_err(|_| NoWidth::NoDirection)?;
    let given = points;
    let points: Vec<[f64; 3]> = given.iter().map(|&p| sub(p, origin)).collect();
    let first = reaches(&points, normal).ok_or(NoWidth::NoPoints)?;
    let found = |r: &Reaches, normal: [f64; 3], at_least: f64, rounding: f64| LeastWidth {
        width: r.far - r.near,
        at_least,
        rounding,
        normal,
        middle: add(origin, scaled(normal, (r.near + r.far) / 2.0)),
    };
    let turn = match facing {
        Facing::Any => None,
        Facing::About(axis) => Some(Turn::new(normal, axis)?),
        Facing::Held if stopped() => return Err(NoWidth::Stopped),
        Facing::Held => {
            // Numbers square to the normal add nothing to a point's place along it.
            let rounding = ROUNDING * largest(given, origin, |p| dot(p, normal.map(f64::abs)));
            return Ok(found(&first, normal, first.far - first.near, rounding));
        }
    };
    let rounding = ROUNDING * largest(given, origin, length);

    // Start with the points that reach farthest along the normal and eight ways across it.
    let mut chosen: Vec<usize> = Vec::with_capacity(MOST_CHOSEN + 2);
    for across in [normal, u, v, add(u, v), sub(u, v)] {
        choose(
            &mut chosen,
            reaches(&points, across).ok_or(NoWidth::NoPoints)?,
        );
    }
    if turn.is_none() {
        // Three that aren't on one line, so planes facing one way alone hold them.
        for i in off_one_line(&points, rounding).ok_or(NoWidth::OnOneLine)? {
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
    }
    let mut best = found(&first, normal, 0.0, rounding);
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
            None => least_of_few(&few).ok_or(NoWidth::OnOneLine)?,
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
            best = found(&all, facing, proven, rounding);
        }
        best.at_least = proven.min(best.width);
        if best.width - best.at_least <= accuracy.max(rounding)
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

/// The most `size` gives for the numbers a point's place from `origin` is worked out from.
fn largest(points: &[[f64; 3]], origin: [f64; 3], size: impl Fn([f64; 3]) -> f64) -> f64 {
    let sizes = points
        .iter()
        .map(|p| size(add(p.map(f64::abs), origin.map(f64::abs))));
    sizes.fold(0.0, f64::max)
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

/// Three of `points` that aren't on one line; `None` when all are, to within `rounding`.
fn off_one_line(points: &[[f64; 3]], rounding: f64) -> Option<[usize; 3]> {
    let &from = points.first()?;
    let farthest = |off: &dyn Fn([f64; 3]) -> f64| {
        let off = points.iter().map(|&p| off(sub(p, from))).enumerate();
        let (i, off) = off.max_by(|a, b| a.1.total_cmp(&b.1))?;
        (off > rounding).then_some(i)
    };
    let end = farthest(&length)?;
    let along = unit(sub(*points.get(end)?, from))?;
    let beside = farthest(&|p| length(cross(p, along)))?;
    Some([0, end, beside])
}

/// The least width of a few points over every way two planes can face, and that way. The planes are
/// closest where they can't turn without moving apart: with three points on one and the fourth on
/// the other, or two on each. Either way both hold two lines between points that aren't parallel, so
/// every such pair is tried, however little is between the two. `None` when there is none: the points
/// lie on one line.
fn least_of_few(points: &[[f64; 3]]) -> Option<(f64, [f64; 3])> {
    let lines = lines_between(&on_grid(points));
    let mut least = None;
    let mut limit = f64::INFINITY;
    for (i, &a) in lines.iter().enumerate() {
        for &b in lines.iter().skip(i + 1) {
            // Only lines that are parallel give no direction.
            let Some((_, facing)) = length_and_unit(whole_cross(a, b).map(|c| c as f64)) else {
                continue;
            };
            if let Some(width) = width_below(points, facing, limit) {
                (least, limit) = (Some((width, facing)), width);
            }
        }
    }
    least
}

/// The lines from each point to each later one.
fn lines_between<T: Copy + std::ops::Sub<Output = T>>(points: &[[T; 3]]) -> Vec<[T; 3]> {
    let line = |a: [T; 3], b: [T; 3]| [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    points
        .iter()
        .enumerate()
        .flat_map(|(i, &a)| points.iter().skip(i + 1).map(move |&b| line(a, b)))
        .collect()
}

/// `points` on the grid. Those all at the origin stay there.
fn on_grid(points: &[[f64; 3]]) -> Vec<[i128; 3]> {
    let reach = points.iter().flatten().fold(0.0, |r, c| c.abs().max(r));
    let steps = |c: f64| (c / reach * GRID).round() as i128;
    points.iter().map(|p| p.map(steps)).collect()
}

/// `a x b`, exactly for lines on the grid.
fn whole_cross(a: [i128; 3], b: [i128; 3]) -> [i128; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The ways planes face that turn about an axis: `along + across cos t + aside sin t`.
struct Turn {
    along: [f64; 3],
    across: [f64; 3],
    aside: [f64; 3],
}

impl Turn {
    /// The turns of the unit `normal` about `axis`. The nearer the two are, the less a turn changes:
    /// nothing when the normal runs along the axis.
    fn new(normal: [f64; 3], axis: [f64; 3]) -> Result<Turn, NoWidth> {
        let axis = unit(axis).ok_or(NoWidth::NoDirection)?;
        let along = scaled(axis, dot(normal, axis));
        let across = sub(normal, along);
        Ok(Turn {
            along,
            across,
            aside: cross(axis, across),
        })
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
