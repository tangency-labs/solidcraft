//! Exact rigid placement from like pairs of points, oriented lines and oriented planes.
//! A direction fixes two turns. A second independent one fixes the remaining roll.
//! After that, the incidence conditions are linear in the translation. A fit must
//! satisfy every condition, including the dependent ones, within the supplied tolerance.
//! A direction that is parallel to earlier ones, or follows from them, but for noise (an imported
//! face written with few digits) fixes no roll, sends the part to no far-off place where they all
//! meet, and may miss by the supplied lean.
//! What the pairs leave free is a set of slides and turns in the target's frame ([`Free`]).

use crate::affine::{self, IDENTITY, Matrix, apply_point};
use crate::vector::{add, cross, dot, length, length_and_unit, scaled, sub, unit_ortho_vectors};

type V = [f64; 3];

/// Infinite line or plane through the picked point, or the point alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reference {
    /// A position.
    Point(V),
    /// An origin and a direction along the line.
    Line(V, V),
    /// An origin and the plane normal.
    Plane(V, V),
}

/// A single rigid placement and its remaining independent motions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Rigid transform in the same frame as the picks.
    pub matrix: Matrix,
    /// Unconstrained rotations.
    pub turns: usize,
    /// Unconstrained translations.
    pub slides: usize,
}

/// The motions that keep every pair: slides along the axes of `frame` and turns about those axes
/// through `centre`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Free {
    /// Where the turns pivot: on a matched point or axis, else at the first plane's origin.
    pub centre: V,
    /// U, V and W, right-handed. W runs along the matched direction.
    pub frame: [V; 3],
    /// The axes the part can slide along.
    pub slides: [bool; 3],
    /// The axes the part can turn about.
    pub turns: [bool; 3],
}

impl Free {
    /// `base` slid by `slide` along the free axes and turned by `turn` (radians) about the free
    /// ones, U first and W last. What the pairs fix stays as it is, whatever its number says.
    /// `None` for a number that is not finite.
    #[must_use]
    pub fn moved(&self, base: &Matrix, slide: V, turn: V) -> Option<Matrix> {
        let mut pose = *base;
        for ((axis, free), angle) in self.frame.into_iter().zip(self.turns).zip(turn) {
            if free && angle != 0. {
                let turned = affine::rotation(self.centre, axis, angle).ok()?;
                pose = affine::then(&pose, &turned).ok()?;
            }
        }
        affine::then(&pose, &affine::translation(self.shift(slide)).ok()?).ok()
    }

    /// The displacement `slide` makes along the free axes.
    #[must_use]
    pub fn shift(&self, slide: V) -> V {
        let mut shift = [0.; 3];
        for ((axis, free), by) in self.frame.into_iter().zip(self.slides).zip(slide) {
            if free {
                shift = add(shift, scaled(axis, by));
            }
        }
        shift
    }

    /// The angles (radians) that make the turn `turn` makes, turned on by `by` about frame axis
    /// `axis`. A part that turns about one axis only adds to that angle.
    #[must_use]
    pub fn turned(&self, turn: V, axis: usize, by: f64) -> Option<V> {
        let mut sum = turn;
        *sum.get_mut(axis)? += by;
        // The angles go on from U to W, so one adds when no later axis has turned.
        if turn.iter().skip(axis + 1).all(|angle| *angle == 0.) {
            return Some(sum);
        }
        let in_frame = |axis: V, angle| affine::rotation([0.; 3], axis, angle).ok();
        let mut m = IDENTITY;
        for (axis, angle) in [X, Y, Z].into_iter().zip(turn) {
            m = affine::then(&m, &in_frame(axis, angle)?).ok()?;
        }
        m = affine::then(&m, &in_frame(*[X, Y, Z].get(axis)?, by)?).ok()?;
        // Rows are the images of the axes: the first is (cv cw, cv sw, -sv).
        let [x, y, z] = [X, Y, Z].map(|axis| apply_point(&m, axis));
        let cos = length([x[0], x[1], 0.]);
        let v = crate::det::atan2(-x[2], cos);
        Some(if cos > ANGLE {
            let u = crate::det::atan2(y[2], z[2]);
            [u, v, crate::det::atan2(x[1], x[0])]
        } else {
            // Half way over, U and W turn alike. Keep W at zero.
            [crate::det::atan2(-z[1], y[1]), v, 0.]
        })
    }

    /// `base` turned over: half a turn about U (`axis` 0) or V (1) through the centre.
    #[must_use]
    pub fn turned_over(&self, base: &Matrix, axis: usize) -> Option<Matrix> {
        let about = *self.frame.get(axis).filter(|_| axis < 2)?;
        let half = affine::rotation(self.centre, about, std::f64::consts::PI).ok()?;
        affine::then(base, &half).ok()
    }
}

impl Reference {
    fn origin(self) -> V {
        match self {
            Self::Point(p) | Self::Line(p, _) | Self::Plane(p, _) => p,
        }
    }

    fn direction(self) -> Option<V> {
        match self {
            Self::Point(_) => None,
            Self::Line(_, d) | Self::Plane(_, d) => Some(d),
        }
    }

    fn checked(self) -> Option<Self> {
        if !self.origin().iter().all(|n| n.is_finite()) {
            return None;
        }
        Some(match self {
            Self::Point(_) => self,
            Self::Line(p, d) => Self::Line(p, length_and_unit(d)?.1),
            Self::Plane(p, d) => Self::Plane(p, length_and_unit(d)?.1),
        })
    }

    /// The other sense of a direction. A point has no direction.
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::Point(_) => self,
            Self::Line(p, d) => Self::Line(p, scaled(d, -1.0)),
            Self::Plane(p, d) => Self::Plane(p, scaled(d, -1.0)),
        }
    }

    /// The same line or plane with its origin at the place on it nearest to `point`: the middle of
    /// a picked face, say, whatever point its surface is stored with. A point stays.
    #[must_use]
    pub fn through(self, point: V) -> Self {
        let (from, Some((_, d))) = (self.origin(), self.direction().and_then(length_and_unit))
        else {
            return self;
        };
        let to = sub(point, from);
        match self {
            Self::Point(_) => self,
            Self::Line(p, dir) => Self::Line(add(p, scaled(d, dot(to, d))), dir),
            Self::Plane(p, normal) => Self::Plane(add(p, reject(to, d)), normal),
        }
    }

    /// The reference carried by a rigid `pose`.
    #[must_use]
    pub fn moved(self, pose: &Matrix) -> Self {
        let (at, along) = (|p| apply_point(pose, p), |d| carried(pose, d));
        match self {
            Self::Point(p) => Self::Point(at(p)),
            Self::Line(p, d) => Self::Line(at(p), along(d)),
            Self::Plane(p, d) => Self::Plane(at(p), along(d)),
        }
    }

    // The vector between points, or the shortest vector from one parallel
    // axis to another (also from an axis to a point). These can fix roll.
    fn separation(self, other: Self) -> Option<V> {
        let v = sub(other.origin(), self.origin());
        match (self, other) {
            (Self::Point(_), Self::Point(_)) => Some(v),
            (Self::Line(_, d), Self::Line(_, e)) if length(cross(d, e)) <= ROLL => {
                Some(reject(v, d))
            }
            (Self::Line(_, d), Self::Point(_)) | (Self::Point(_), Self::Line(_, d)) => {
                Some(reject(v, d))
            }
            _ => None,
        }
    }
}

// Use unit-vector chord length for the angular residual, independent of model units.
const ANGLE: f64 = 1.0e-9;

/// A picked direction fixes the roll only when it leans more than this from the first one, about
/// 0.06 degrees. Below, it is taken as parallel: the roll it would give is noise, or at best a
/// guess, and a refusal is better than a part turned by any angle.
const ROLL: f64 = 1.0e-3;

/// A direction carried by a rigid `pose`: its turn alone.
fn carried(pose: &Matrix, d: V) -> V {
    let mut turn = *pose;
    turn[3] = IDENTITY[3];
    apply_point(&turn, d)
}

fn reject(v: V, n: V) -> V {
    sub(v, scaled(n, dot(n, v)))
}

/// Fix the first direction with a shortest turn. Fix roll using a second
/// direction projected perpendicular to it. Collinear conditions are checked
/// again on the final result, so their order cannot hide an incompatibility.
#[derive(Default)]
struct Turn {
    first: Option<(V, V)>,
    fixed: Option<Matrix>,
}

impl Turn {
    /// `apart`: how far both directions must lean from the first ones to fix the roll.
    fn add(&mut self, a: V, b: V, apart: f64) -> Option<()> {
        let Some((x, u)) = self.first else {
            self.first = Some((a, b));
            return Some(());
        };
        if self.fixed.is_none() && length(cross(x, a)) > apart && length(cross(u, b)) > apart {
            let [x, y, z] = unit_ortho_vectors(x, Some(a)).ok()?;
            let [u, v, w] = unit_ortho_vectors(u, Some(b)).ok()?;
            let image = |e| {
                let direction = add(
                    add(scaled(u, dot(e, x)), scaled(v, dot(e, y))),
                    scaled(w, dot(e, z)),
                );
                length_and_unit(direction).map(|(_, unit)| unit)
            };
            self.fixed = Some(affine::about([0.; 3], image(X)?, image(Y)?, image(Z)?));
        }
        Some(())
    }

    fn matrix(self) -> Option<(Matrix, usize)> {
        if let Some(m) = self.fixed {
            return Some((m, 0));
        }
        let Some((a, b)) = self.first else {
            return Some((IDENTITY, 3));
        };
        // The axis is made unit here: `rotation` takes one as short as a tiny lean's for none.
        let turn = match length_and_unit(cross(a, b)) {
            Some((sin, axis)) if sin > affine::FRAME_LEAN => {
                affine::rotation([0.; 3], axis, crate::det::atan2(sin, dot(a, b))).ok()?
            }
            _ if dot(a, b) > 0. => IDENTITY,
            _ => {
                let [_, normal, _] = unit_ortho_vectors(a, None).ok()?;
                affine::rotation([0.; 3], normal, std::f64::consts::PI).ok()?
            }
        };
        Some((turn, 1))
    }
}

const X: V = [1., 0., 0.];
const Y: V = [0., 1., 0.];
const Z: V = [0., 0., 1.];

/// What the target of a pair asks of the translation, given the targets before it.
#[derive(Default)]
struct Asked {
    /// The slides it fixes: the normal to measure along, and what the slides fixed before leave of
    /// that normal, made unit, to move along.
    fixes: Vec<(V, V)>,
    /// How far its direction misses the earlier ones it depends on, when that is only noise.
    noise: f64,
}

/// What each target asks, in pick order. The directions must be unit.
///
/// Planes and axes that lean apart by noise do meet, but far away. What the slides fixed before
/// leave of a normal therefore fixes a slide only when it is longer than `lean`. The check of the
/// placement tells whether such a pair fits where the part is.
fn ask(pairs: &[(Reference, Reference)], lean: f64) -> Option<Vec<Asked>> {
    let mut directions: Vec<V> = Vec::new();
    let mut fixed: Vec<V> = Vec::new();
    let mut all = Vec::new();
    for &(_, target) in pairs {
        let mut asked = Asked::default();
        if let Some(d) = target.direction() {
            asked.noise = directions
                .iter()
                .map(|&u| length(cross(u, d)))
                .find(|off| *off <= lean)
                .unwrap_or(0.);
            directions.push(d);
        }
        let normals = match target {
            Reference::Point(_) => vec![X, Y, Z],
            Reference::Plane(_, n) => vec![n],
            Reference::Line(_, d) => {
                let [_, x, y] = unit_ortho_vectors(d, None).ok()?;
                vec![x, y]
            }
        };
        for _ in &normals {
            // Take the normal with the most left first (of equals, the first). A slide fixed by one
            // with little left would magnify the noise in it.
            let most = normals
                .iter()
                .rev()
                .filter_map(|&n| {
                    // Twice, as rounding shows when little is left.
                    let left = fixed.iter().chain(&fixed).fold(n, |n, &v| reject(n, v));
                    length_and_unit(left).map(|(size, unit)| (size, n, unit))
                })
                .max_by(|(a, ..), (b, ..)| a.total_cmp(b));
            let Some((size, n, unit)) = most else { break };
            if size <= lean || fixed.len() == 3 {
                asked.noise = asked.noise.max(size);
                break;
            }
            fixed.push(unit);
            asked.fixes.push((n, unit));
        }
        all.push(asked);
    }
    Some(all)
}

/// Fit in pick order. The first point stays as close as possible to its initial
/// position in free directions. `None` if a pair is incompatible, a direction is
/// degenerate, an input is non-finite, or the final residual exceeds `tolerance`.
///
/// `lean` is the angle in radians by which matched directions may miss each other, such as the
/// length that may be lost over the size of the part. Where directions do lean, a position may
/// be off by as much as that lean makes over the distance between the picks.
#[must_use]
pub fn fit(matches: &[(Reference, Reference)], tolerance: f64, lean: f64) -> Option<Placement> {
    solve(matches, tolerance, lean).map(|(placement, _)| placement)
}

/// [`fit`] for a part that already stands at `start`: it moves on from there, so a slide or turn
/// the new pairs leave alone stays. The pairs and the returned matrix are those of the part before
/// any move. With the placement come the motions left, U taken from `axes` (the part's own X and
/// Y before any move): the first of them that does not run along W, laid square to it.
#[must_use]
pub fn fit_from(
    start: &Matrix,
    matches: &[(Reference, Reference)],
    axes: [V; 2],
    tolerance: f64,
    lean: f64,
) -> Option<(Placement, Free)> {
    let moved: Vec<_> = matches.iter().map(|(a, b)| (a.moved(start), *b)).collect();
    let (step, solved) = solve(&moved, tolerance, lean)?;
    let matrix = affine::then(start, &step.matrix).ok()?;
    let placement = Placement { matrix, ..step };
    Some((placement, free(&placement, &solved, matches, axes)?))
}

/// Whether the part at `pose` keeps every pair, with the same `tolerance` and `lean` as [`fit`].
#[must_use]
pub fn holds(pose: &Matrix, matches: &[(Reference, Reference)], tolerance: f64, lean: f64) -> bool {
    let lean = lean.clamp(ANGLE, ROLL);
    let checked = |&(a, b): &(Reference, Reference)| Some((a.checked()?, b.checked()?));
    let Some(pairs) = matches.iter().map(checked).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let Some(&(start, end)) = pairs.first() else {
        return true;
    };
    let Some(asked) = ask(&pairs, lean) else {
        return false;
    };
    let reach = pairs.iter().fold(0_f64, |far, &(a, b)| {
        far.max(length(sub(a.origin(), start.origin())))
            .max(length(sub(b.origin(), end.origin())))
    });
    pairs.iter().zip(&asked).all(|(&(a, b), asked)| {
        let a = a.moved(pose);
        let delta = sub(a.origin(), b.origin());
        let mut tolerance = tolerance;
        match (a.direction(), b.direction()) {
            (Some(d), Some(e)) => {
                let error = length(sub(d, e));
                // Not a number is no match either.
                if !error.is_finite() || error > lean {
                    return false;
                }
                // The picks of both sides stand that far along directions that lean.
                tolerance += (error + 2. * asked.noise) * (reach + length(delta));
            }
            (None, None) => {}
            _ => return false,
        }
        let error = match (a, b) {
            (Reference::Point(_), Reference::Point(_)) => length(delta),
            (Reference::Line(..), Reference::Line(_, d)) => length(reject(delta, d)),
            (Reference::Plane(..), Reference::Plane(_, n)) => dot(delta, n).abs(),
            _ => return false,
        };
        error <= tolerance
    })
}

/// What [`solve`] found on its way: the directions of travel the pairs fix, and the one direction
/// the part can still turn about.
struct Solved {
    fixed: Vec<V>,
    axis: Option<V>,
}

fn free(
    placement: &Placement,
    solved: &Solved,
    matches: &[(Reference, Reference)],
    axes: [V; 2],
) -> Option<Free> {
    let [x, y] = axes.map(|axis| carried(&placement.matrix, axis));
    // One turn is about W. Without any, W is the first matched direction, and with a point alone
    // the part's own Z.
    let along = solved
        .axis
        .or_else(|| matches.iter().find_map(|(_, b)| b.direction()));
    let w = match along {
        Some(d) => affine::canonical_axis_direction(length_and_unit(d)?.1),
        None => length_and_unit(cross(x, y))?.1,
    };
    let square = |d: V| Some(reject(length_and_unit(d)?.1, w)).filter(|r| length(*r) > SQUARE);
    let own = square(x).or_else(|| square(y))?;
    // Slides left square to W: any of them, or the one along which two planes meet.
    let left = |d: V| solved.fixed.iter().fold(d, |d, n| reject(d, *n));
    let [_, across, _] = unit_ortho_vectors(w, Some(own)).ok()?;
    let candidates = [across, cross(w, across)].map(left);
    let mut u = across;
    let along_w = length(left(w)) > SQUARE;
    let square_slides = placement.slides.checked_sub(usize::from(along_w))?;
    if square_slides == 1 {
        let [p, q] = candidates;
        let longest = if length(p) >= length(q) { p } else { q };
        u = length_and_unit(reject(longest, w))?.1;
        if dot(u, across) < 0. {
            u = scaled(u, -1.);
        }
    }
    let v = cross(w, u);
    let (one, two) = (square_slides >= 1, square_slides == 2);
    let centre = |kind: fn(&Reference) -> bool| {
        matches
            .iter()
            .map(|(a, _)| a)
            .find(|a| kind(a))
            .map(|a| a.moved(&placement.matrix).origin())
    };
    Some(Free {
        centre: centre(|a| matches!(a, Reference::Point(_)))
            .or_else(|| centre(|a| matches!(a, Reference::Line(..))))
            .or_else(|| centre(|_| true))?,
        frame: [u, v, w],
        slides: [one, two, along_w],
        turns: match placement.turns {
            0 => [false; 3],
            1 => [false, false, true],
            _ => [true; 3],
        },
    })
}

// A sine: how far a direction must lean from another to give a direction square to it.
const SQUARE: f64 = 1.0e-6;

fn solve(
    matches: &[(Reference, Reference)],
    tolerance: f64,
    lean: f64,
) -> Option<(Placement, Solved)> {
    if !tolerance.is_finite() || tolerance <= 0. || lean.is_nan() {
        return None;
    }
    let lean = lean.clamp(ANGLE, ROLL);
    let mut turn = Turn::default();
    let mut pairs: Vec<(Reference, Reference)> = Vec::new();
    for &(a, b) in matches {
        let (a, b) = (a.checked()?, b.checked()?);
        if std::mem::discriminant(&a) != std::mem::discriminant(&b) {
            return None;
        }
        if let Some(d) = a.direction() {
            turn.add(d, b.direction()?, ROLL)?;
        }
        pairs.push((a, b));
    }

    // A short baseline magnifies subtraction error into a turn that can miss
    // distant points. Use the longest baseline, then the greatest perpendicular
    // separation for roll. A picked direction takes precedence over either.
    for _ in 0..2 {
        if turn.fixed.is_some() {
            break;
        }
        let mut best = None;
        let mut longest = tolerance;
        for (i, &(a, b)) in pairs.iter().enumerate() {
            for &(s, t) in pairs.iter().take(i) {
                let (Some(d), Some(e)) = (s.separation(a), t.separation(b)) else {
                    continue;
                };
                let lever = match turn.first {
                    Some((x, u)) => length(cross(x, d)).min(length(cross(u, e))),
                    None => length(d).min(length(e)),
                };
                if lever > longest {
                    longest = lever;
                    best = Some((d, e));
                }
            }
        }
        let Some((d, e)) = best else { break };
        turn.add(length_and_unit(d)?.1, length_and_unit(e)?.1, ANGLE)?;
    }

    let axis = turn.first.map(|(_, b)| b).filter(|_| turn.fixed.is_none());
    let (rotation, turns) = turn.matrix()?;
    let anchor = pairs.first()?.0.origin();
    let mut shift = sub(anchor, apply_point(&rotation, anchor));
    let asked = ask(&pairs, lean)?;
    for (&(a, b), asked) in pairs.iter().zip(&asked) {
        let need = sub(b.origin(), apply_point(&rotation, a.origin()));
        for &(n, unit) in &asked.fixes {
            shift = add(shift, scaled(unit, dot(n, sub(need, shift)) / dot(n, unit)));
        }
    }

    let matrix = affine::then(&rotation, &affine::translation_of(shift)).ok()?;
    if !holds(&matrix, &pairs, tolerance, lean) {
        return None;
    }
    let fixed: Vec<V> = asked
        .iter()
        .flat_map(|asked| asked.fixes.iter().map(|&(_, unit)| unit))
        .collect();
    let placement = Placement {
        matrix,
        turns,
        slides: 3 - fixed.len(),
    };
    Some((placement, Solved { fixed, axis }))
}

#[cfg(test)]
mod tests {
    use super::Reference::{Line, Plane, Point};
    use super::*;

    const O: V = [0.; 3];
    const TOL: f64 = 1e-7;
    const LEAN: f64 = 1e-5;

    fn close(a: V, b: V) -> bool {
        length(sub(a, b)) < 1e-9
    }

    fn at(m: &Matrix, p: V) -> V {
        apply_point(m, p)
    }

    #[test]
    fn a_plane_leaves_two_slides_and_a_turn_and_a_second_plane_keeps_the_slide_along_both() {
        // The bottom of a 10 x 4 x 2 tab on a plate's top at z = 10, normals opposed.
        let seat = (
            Plane([5., 2., 0.], [0., 0., -1.]),
            Plane([30., 20., 10.], [0., 0., -1.]),
        );
        let (p, free) = fit_from(&IDENTITY, &[seat], [X, Y], TOL, LEAN).unwrap();
        assert_eq!(
            (free.frame, free.slides, free.turns),
            ([X, Y, Z], [true, true, false], [false, false, true])
        );
        assert!(
            close(free.centre, [5., 2., 10.]),
            "the middle of the picked face: {:?}",
            free.centre
        );
        let slid = free.moved(&p.matrix, [20., 0., 7.], [1., 1., 0.]).unwrap();
        assert!(
            close(at(&slid, O), [20., 0., 10.]),
            "fixed directions stay whatever their number says"
        );
        let turned = free
            .moved(
                &p.matrix,
                [20., 0., 0.],
                [0., 0., std::f64::consts::FRAC_PI_2],
            )
            .unwrap();
        assert!(
            close(at(&turned, O), [27., -3., 10.])
                && close(at(&turned, [10., 4., 2.]), [23., 7., 12.])
        );
        // The back faces flush: only the slide along X is left, and X stays.
        let back = (Plane([5., 4., 1.], Y), Plane([30., 40., 5.], Y));
        let (p, free) = fit_from(&slid, &[seat, back], [X, Y], TOL, LEAN).unwrap();
        assert!(close(at(&p.matrix, O), [20., 36., 10.]));
        assert_eq!(
            (free.frame[0], free.slides, free.turns),
            (X, [true, false, false], [false; 3])
        );
        assert!(
            holds(&p.matrix, &[seat, back], TOL, LEAN) && !holds(&slid, &[seat, back], TOL, LEAN)
        );
    }

    /// The turn between directions this close has an axis of length 1e-13 (review of #37748). It
    /// seats the part and leaves the same motions as one that already lies flat.
    #[test]
    fn a_plane_a_tiny_angle_off_seats_from_where_the_part_is() {
        let start = affine::translation([20., 7., 3.]).unwrap();
        let tilted = [1e-13, 0., 1.];
        for (from, to) in [(tilted, Z), (Z, tilted)] {
            let seat = (Plane(O, from), Plane([30., 20., 10.], to));
            let (p, free) = fit_from(&start, &[seat], [X, Y], TOL, LEAN).unwrap();
            assert_eq!(
                (free.slides, free.turns),
                ([true, true, false], [false, false, true])
            );
            assert!(close(at(&p.matrix, O), [20., 7., 10.]));
            assert!(holds(&p.matrix, &[seat], TOL, LEAN));
        }
    }

    /// A second plane pair whose normal is 1e-7 rad off the first leaves the motions the first one
    /// left, and both pairs hold wherever these take the part (review of #37748). Solved for its
    /// own normal it would send the part 5 mm along X and fix that slide.
    #[test]
    fn a_second_plane_parallel_but_for_noise_leaves_the_slides_and_the_turn() {
        let n = [1e-7, 0., 1.];
        // The part's faces are 2 mm apart, as are the two they go on.
        let seat = (Plane(O, Z), Plane([30., 20., 10.], Z));
        let step = |z| (Plane([5., 0., 2.], n), Plane([30., 60., z], n));
        let start = affine::translation([20., 7., 3.]).unwrap();
        let (p, free) = fit_from(&start, &[seat, step(12.)], [X, Y], TOL, LEAN).unwrap();
        assert_eq!(
            (free.frame, free.slides, free.turns),
            ([X, Y, Z], [true, true, false], [false, false, true])
        );
        assert!(close(at(&p.matrix, O), [20., 7., 10.]));
        let far = free
            .moved(&p.matrix, [500., -300., 0.], [0., 0., 2.])
            .unwrap();
        assert!(holds(&far, &[seat, step(12.)], TOL, LEAN));
        // Target faces 2.001 mm apart are a conflict: the lean explains 2e-7 of the picks' distances
        // (40 mm and 53 mm), some 0.00002 mm.
        assert!(fit_from(&start, &[seat, step(12.001)], [X, Y], TOL, LEAN).is_none());
        assert!(!holds(&p.matrix, &[seat, step(12.001)], TOL, LEAN));
    }

    /// A third direction that follows from the first two but for 1e-6 rad leaves their slide, and
    /// all three pairs hold along it (review of #37748): a second side or an axis after a seat and
    /// a side, and the third side of a hexagon.
    #[test]
    fn a_third_direction_off_by_noise_leaves_the_slide_and_holds_along_it() {
        let flat = |n| (Plane(O, n), Plane(O, n));
        let (t, half) = (1e-6, 0.75_f64.sqrt());
        let (side, edge, hexagon) = ([1., t, 0.], [t, 1., 0.], [-0.5, half, t]);
        // The third pair's picks stand 50 mm apart along the slide.
        for (first, second, third) in [
            (Z, X, [Plane([0., 50., 0.], side), Plane(O, side)]),
            (Z, X, [Line([0., 50., 0.], edge), Line(O, edge)]),
            (
                X,
                [0.5, half, 0.],
                [Plane([0., 0., 50.], hexagon), Plane(O, hexagon)],
            ),
        ] {
            let [from, to] = third;
            let pairs = [flat(first), flat(second), (from, to)];
            let (p, free) = fit_from(&IDENTITY, &pairs, [X, Y], TOL, LEAN).unwrap();
            assert_eq!(
                (free.slides, free.turns),
                ([true, false, false], [false; 3])
            );
            assert!(close(at(&p.matrix, O), O) && holds(&p.matrix, &pairs, TOL, LEAN));
            // Slid by s, the third pair is (50 + s) t off, and the lean explains twice that.
            for by in [-500., 500.] {
                let slid = free.moved(&p.matrix, [by; 3], O).unwrap();
                assert!((length(at(&slid, O)) - 500.).abs() < 1e-9);
                assert!(holds(&slid, &pairs, TOL, LEAN), "{third:?} slid by {by}");
            }
            // With its target 0.001 mm further along X, the third pair is at least 0.0005 mm off.
            // The lean explains 2 t (50 + 50) = 0.0002 mm.
            let off = to.moved(&affine::translation([1e-3, 0., 0.]).unwrap());
            let pairs = [flat(first), flat(second), (from, off)];
            assert!(!holds(&p.matrix, &pairs, TOL, LEAN), "{third:?}");
        }
    }

    #[test]
    fn an_axis_leaves_the_slide_and_turn_along_it() {
        let axis = (Line([100., 20., 6.], Z), Line([45., 20., 10.], Z));
        let (p, free) = fit_from(&IDENTITY, &[axis], [X, Y], TOL, LEAN).unwrap();
        assert_eq!(
            (free.slides, free.turns),
            ([false, false, true], [false, false, true])
        );
        assert!(close(free.centre, [45., 20., 6.]));
        let slid = free.moved(&p.matrix, [3., 3., 4.], O).unwrap();
        assert!(close(at(&slid, [100., 20., 0.]), [45., 20., 4.]));
        assert!(holds(&slid, &[axis], TOL, LEAN));
        // The origin of a line or plane goes to the middle of what was picked.
        assert_eq!(axis.0.through([104., 20., 3.]), Line([100., 20., 3.], Z));
        assert_eq!(
            Plane([0., 0., 2.], Z).through([5., 2., 9.]),
            Plane([5., 2., 2.], Z)
        );
        // An axis along the part's own X takes U from its Y.
        let (_, free) =
            fit_from(&IDENTITY, &[(Line(O, X), Line(O, X))], [X, Y], TOL, LEAN).unwrap();
        assert_eq!(free.frame, [Y, Z, X]);
    }

    #[test]
    fn turning_over_about_u_and_v_differ_and_keep_the_reversed_pair() {
        let seat = (Plane(O, Z), Plane([30., 20., 10.], Z));
        let (p, free) = fit_from(&IDENTITY, &[seat], [X, Y], TOL, LEAN).unwrap();
        for (axis, corner) in [(0, [10., -4., 8.]), (1, [-10., 4., 8.])] {
            let over = free.turned_over(&p.matrix, axis).unwrap();
            assert!(
                close(at(&over, [10., 4., 2.]), corner),
                "{axis}: {:?}",
                at(&over, [10., 4., 2.])
            );
            assert!(
                holds(&over, &[(seat.0, seat.1.reversed())], TOL, LEAN)
                    && !holds(&over, &[seat], TOL, LEAN)
            );
        }
        assert!(free.turned_over(&p.matrix, 2).is_none());
    }

    #[test]
    fn a_point_leaves_three_turns_about_it_whose_angles_make_the_turn_dragged() {
        let pair = (Point(X), Point([5., 6., 7.]));
        let (p, free) = fit_from(&IDENTITY, &[pair], [X, Y], TOL, LEAN).unwrap();
        assert_eq!(
            (free.slides, free.turns, free.centre),
            ([false; 3], [true; 3], [5., 6., 7.])
        );
        let angles = [0.3, -0.4, 0.5];
        for (axis, by) in [(0, 0.7), (1, 1.9), (2, -0.2)] {
            let before = free.moved(&p.matrix, O, angles).unwrap();
            let want = affine::then(
                &before,
                &affine::rotation(free.centre, free.frame[axis], by).unwrap(),
            )
            .unwrap();
            let got = free
                .moved(&p.matrix, O, free.turned(angles, axis, by).unwrap())
                .unwrap();
            for q in [O, X, Y, Z] {
                assert!(close(at(&got, q), at(&want, q)), "{axis}");
            }
            assert!(holds(&got, &[pair], TOL, LEAN));
        }
        assert_eq!(
            free.turned([0.2, 0., 0.], 0, 0.1).unwrap(),
            [0.2 + 0.1, 0., 0.]
        );
        // Half way over about V, where U and W turn alike.
        let quarter = std::f64::consts::FRAC_PI_2;
        let got = free
            .moved(
                &IDENTITY,
                O,
                free.turned([0., quarter, 0.], 0, 0.3).unwrap(),
            )
            .unwrap();
        let want = affine::then(
            &affine::rotation(free.centre, Y, quarter).unwrap(),
            &affine::rotation(free.centre, X, 0.3).unwrap(),
        )
        .unwrap();
        assert!(close(at(&got, Z), at(&want, Z)) && close(at(&got, X), at(&want, X)));
    }
}
