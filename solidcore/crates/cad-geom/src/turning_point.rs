//! Equations that can only just be met: a point 10 mm from the origin on a line that is 10 mm
//! away, links stretched to their full length, a circle touching a line at the end of its reach.
//!
//! There the equations' gradients are linearly dependent, and what is left over once the ones that
//! are independent are met, the *slack*, has a turning point: it grows with the square of the way
//! from the solution. An iteration that stops at a residual of 1e-9 mm is then still 1.4e-4 mm
//! away from it (at 10 mm), and rounding alone hides 1e-7 mm. The slack's own slope is zero at the
//! solution and grows in proportion to the way from it, so [`settle`] looks for that instead.

/// The unknowns or the equations [`settle`] takes at most: its work grows with their cube.
pub const MAX_SIZE: usize = 800;

/// A row this near (as a share of its length) to the span of the rows before it is dependent on
/// them. A pose that misses its equations by 1e-9 mm is nearer than this for lengths of 0.002 mm
/// and up.
const DEPENDENT: f64 = 1e-3;
/// The Newton steps taken at most. Each leaves about a thousandth of the way.
const ROUNDS: usize = 5;
/// A step of this share of the largest unknown is the last.
const SETTLED: f64 = 1e-11;
/// The independent directions one slack is followed along at most.
const DIRECTIONS: usize = 24;
/// Below this share of the sharpest curvature a direction is one the slack leaves free.
const FREE: f64 = 1e-3;
/// What is left of a way below this share of it, once the directions found are taken out, is
/// rounding.
const SPENT: f64 = 1e-4;
/// The share of the way over which a curvature hardly changes that a slope is read over.
const NEAR: f64 = 1.0 / 64.0;
/// A slack below this share of the tolerance an iteration stopped at is none: beside a turning
/// point the last step divides it by four.
const IMPLIED: f64 = 1.0 / 64.0;
/// So is one that rounding alone gives at the size of the unknowns.
const NOISE: f64 = 8.0 * f64::EPSILON;
/// Below this share of the largest unknown a residual is rounding.
const ROUNDING: f64 = 64.0 * f64::EPSILON;

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `a += by * b`.
fn add(a: &mut [f64], b: &[f64], by: f64) {
    for (a, b) in a.iter_mut().zip(b) {
        *a += by * b;
    }
}

fn shrink(v: &mut [f64], by: f64) {
    for x in v {
        *x /= by;
    }
}

fn largest(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |m, x| {
        if x.is_finite() {
            m.max(x.abs())
        } else {
            f64::INFINITY
        }
    })
}

/// `v` as a unit vector.
fn unit(mut v: Vec<f64>) -> Option<Vec<f64>> {
    let len = dot(&v, &v).sqrt();
    if !(len.is_finite() && len > 0.0) {
        return None;
    }
    shrink(&mut v, len);
    Some(v)
}

/// The caller stopped the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// A system of equations, read at a pose.
pub trait Equations {
    /// What each equation is missed by at `x`.
    ///
    /// # Errors
    /// [`Stopped`] ends [`settle`]'s work.
    fn residuals(&mut self, x: &[f64]) -> Result<Vec<f64>, Stopped>;
    /// The gradient of each equation at `x`, in the order of [`Equations::residuals`].
    ///
    /// # Errors
    /// [`Stopped`] ends [`settle`]'s work.
    fn gradients(&mut self, x: &[f64]) -> Result<Vec<Vec<f64>>, Stopped>;
}

/// What an equation leaves at a pose once the independent ones it depends on are met.
struct Slack {
    /// The equation.
    row: usize,
    /// Its weight and theirs in the slack, by equation.
    weights: Vec<f64>,
}

impl Slack {
    fn along<'a, E: Equations + ?Sized>(
        &'a self,
        eq: &'a mut E,
        x: &'a [f64],
        dir: &'a [f64],
    ) -> Along<'a, E> {
        Along {
            eq,
            x,
            dir,
            weights: &self.weights,
        }
    }

    /// How its gradient turns along `dir`, read well within `reach` of `x`.
    fn turned<E: Equations + ?Sized>(
        &self,
        eq: &mut E,
        x: &[f64],
        split: &Split,
        dir: &[f64],
        reach: f64,
    ) -> Result<Vec<f64>, Stopped> {
        let h = NEAR * reach;
        let mut turned = vec![0.0; x.len()];
        for by in [h, -h] {
            let mut there = x.to_vec();
            add(&mut there, dir, by);
            for (row, weight) in eq.gradients(&there)?.iter().zip(&self.weights) {
                add(&mut turned, row, weight / (2.0 * by));
            }
        }
        Ok(split.free_part(turned))
    }
}

/// The equations' gradients taken apart: an orthonormal basis of the independent ones, each vector
/// with the weights of the equations it is made of, and the slacks of the others.
struct Split {
    basis: Vec<(Vec<f64>, Vec<f64>)>,
    slacks: Vec<Slack>,
}

impl Split {
    fn of(gradients: Vec<Vec<f64>>) -> Self {
        let count = gradients.len();
        let mut split = Split {
            basis: Vec::new(),
            slacks: Vec::new(),
        };
        for (row, mut rest) in gradients.into_iter().enumerate() {
            let len = dot(&rest, &rest).sqrt();
            if !(len.is_finite() && len > 0.0) {
                continue;
            }
            let mut weights = vec![0.0; count];
            if let Some(own) = weights.get_mut(row) {
                *own = 1.0 / len;
            }
            shrink(&mut rest, len);
            // Twice, so that rounding leaves nothing along the basis.
            for _ in 0..2 {
                for (dir, made_of) in &split.basis {
                    let along = dot(dir, &rest);
                    add(&mut rest, dir, -along);
                    add(&mut weights, made_of, -along);
                }
            }
            let left = dot(&rest, &rest).sqrt();
            if left > DEPENDENT {
                shrink(&mut rest, left);
                shrink(&mut weights, left);
                split.basis.push((rest, weights));
            } else {
                split.slacks.push(Slack { row, weights });
            }
        }
        split
    }

    /// `v` without its part along the independent gradients: a way that keeps those equations.
    fn free_part(&self, mut v: Vec<f64>) -> Vec<f64> {
        for _ in 0..2 {
            for (dir, _) in &self.basis {
                let along = dot(dir, &v);
                add(&mut v, dir, -along);
            }
        }
        v
    }

    /// The shortest step that meets the independent equations, missed by `residuals`.
    fn step(&self, residuals: &[f64], n: usize) -> Vec<f64> {
        let mut step = vec![0.0; n];
        for (dir, weights) in &self.basis {
            add(&mut step, dir, -dot(weights, residuals));
        }
        step
    }
}

/// The slack along one line through a pose.
struct Along<'a, E: Equations + ?Sized> {
    eq: &'a mut E,
    x: &'a [f64],
    dir: &'a [f64],
    weights: &'a [f64],
}

impl<E: Equations + ?Sized> Along<'_, E> {
    fn at(&mut self, by: f64) -> Result<f64, Stopped> {
        let mut x = self.x.to_vec();
        add(&mut x, self.dir, by);
        Ok(dot(self.weights, &self.eq.residuals(&x)?))
    }

    /// Its curvature, and a way over which that hardly changes; `None` where it has none that
    /// shows. `size` is the largest unknown.
    fn curvature(&mut self, here: f64, size: f64) -> Result<Option<(f64, f64)>, Stopped> {
        let mut before = f64::NAN;
        let mut h = 0.25 * size;
        for _ in 0..14 {
            let bow = self.at(h)? + self.at(-h)? - 2.0 * here;
            if bow.abs() < 1e4 * f64::EPSILON * size {
                return Ok(None);
            }
            let now = bow / (h * h);
            if (now - before).abs() <= 0.02 * now.abs() {
                return Ok(Some((now, h)));
            }
            before = now;
            h *= 0.25;
        }
        Ok(None)
    }

    /// Its slope, from four points up to `2 h` away: the error goes with the fourth power of `h`.
    fn slope(&mut self, h: f64) -> Result<f64, Stopped> {
        let near = self.at(h)? - self.at(-h)?;
        let far = self.at(2.0 * h)? - self.at(-2.0 * h)?;
        Ok((8.0 * near - far) / (12.0 * h))
    }
}

/// A direction a slack bends in, its curvature there and a way over which that hardly changes.
struct Bend {
    dir: Vec<f64>,
    curvature: f64,
    reach: f64,
    /// How the slack's gradient turns along it.
    turned: Vec<f64>,
}

/// A way that leans on every direction, no two of them alike.
fn scattered(n: usize) -> Vec<f64> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        out.push(1.0 + (state >> 11) as f64 / (1_u64 << 53) as f64);
    }
    out
}

/// Every direction `slack` bends in at `x`, each conjugate to the ones before it, so that a step
/// along one leaves the slope along the others. `None` where it has no turning point: it bends up
/// one way and down another, and the equations have more solutions than one, or it does not bend.
///
/// The gradient turns only toward directions the slack bends in, so following how it turns finds
/// them, and nothing of what the equations leave free. It starts from a way that leans on all of
/// them, and again until that finds no other.
fn bends<E: Equations + ?Sized>(
    eq: &mut E,
    x: &[f64],
    split: &Split,
    slack: &Slack,
    here: f64,
    size: f64,
) -> Result<Option<Vec<Bend>>, Stopped> {
    let mut out: Vec<Bend> = Vec::new();
    let ways = x.len().saturating_sub(split.basis.len()).min(DIRECTIONS);
    let mut next: Option<Vec<f64>> = None;
    while out.len() < ways {
        let last = next.is_none();
        let mut way = if let Some(way) = next.take() {
            way
        } else {
            let Some(any) = unit(split.free_part(scattered(x.len()))) else {
                break;
            };
            let Some((_, reach)) = slack.along(eq, x, &any).curvature(here, size)? else {
                break;
            };
            slack.turned(eq, x, split, &any, reach)?
        };
        let len = dot(&way, &way).sqrt();
        for _ in 0..2 {
            for bend in &out {
                let share = dot(&way, &bend.turned) / bend.curvature;
                add(&mut way, &bend.dir, -share);
            }
        }
        let way = split.free_part(way);
        let mut found = None;
        if dot(&way, &way).sqrt() > SPENT * len
            && let Some(dir) = unit(way)
            && let Some((rough, reach)) = slack.along(eq, x, &dir).curvature(here, size)?
        {
            let turned = slack.turned(eq, x, split, &dir, reach)?;
            let curvature = dot(&turned, &dir);
            let sharpest = out.iter().fold(0.0_f64, |m, b| m.max(b.curvature.abs()));
            found = ((curvature - rough).abs() <= 0.1 * rough.abs()
                && rough.abs() > FREE * sharpest)
                .then_some(Bend {
                    dir,
                    curvature,
                    reach,
                    turned,
                });
        }
        match found {
            Some(bend) => {
                let other_way = |b: &Bend| b.curvature.signum() != bend.curvature.signum();
                if out.first().is_some_and(other_way) {
                    return Ok(None);
                }
                next = Some(bend.turned.clone());
                out.push(bend);
            }
            None if last => break,
            None => {}
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The solution next to `x` of equations that can only just be met, exactly: where the slack of
/// the equations that depend on others turns. `x` is a pose an iteration ended at, with every
/// residual near `tol`.
///
/// `None` where there is no such solution: the equations are independent there, or have others
/// beside it, the solution would be farther away than what `x` misses the equations by explains,
/// or it would miss them by more than `x` does. Equations out of reach by less than `tol` are
/// taken as met at the end of their reach.
#[must_use]
pub fn settle<E: Equations + ?Sized>(eq: &mut E, x: &[f64], tol: f64) -> Option<Vec<f64>> {
    settled(eq, x, tol).ok().flatten()
}

fn settled<E: Equations + ?Sized>(
    eq: &mut E,
    x: &[f64],
    tol: f64,
) -> Result<Option<Vec<f64>>, Stopped> {
    if x.is_empty() || x.len() > MAX_SIZE {
        return Ok(None);
    }
    let start = eq.residuals(x)?;
    if start.len() > MAX_SIZE {
        return Ok(None);
    }
    let size = largest(x).max(f64::MIN_POSITIVE);
    let before = largest(&start);
    if !(size.is_finite() && before.is_finite()) {
        return Ok(None);
    }
    let mut at = x.to_vec();
    // The slacks that turn here, by their equation, and the directions they bend in.
    let mut turning: Vec<(usize, Vec<Bend>)> = Vec::new();
    // Whether a slack stays on the side it bends to: the equations are out of reach.
    let mut beyond = false;
    for round in 0..ROUNDS {
        let residuals = eq.residuals(&at)?;
        let split = Split::of(eq.gradients(&at)?);
        if round == 0 {
            for slack in &split.slacks {
                let here = dot(&slack.weights, &residuals);
                // An equation the others imply is met with them, to rounding.
                if here.abs() < (IMPLIED * tol).max(NOISE * size) {
                    continue;
                }
                if let Some(found) = bends(eq, &at, &split, slack, here, size)? {
                    turning.push((slack.row, found));
                }
            }
        }
        let mut step = split.step(&residuals, at.len());
        beyond = false;
        let mut kept = Vec::new();
        for (row, found) in std::mem::take(&mut turning) {
            let Some(slack) = split.slacks.iter().find(|s| s.row == row) else {
                continue;
            };
            let here = dot(&slack.weights, &residuals);
            let mut way = vec![0.0; at.len()];
            // What the way adds to the slack: it falls by this much toward its turning point.
            let mut climbed = 0.0;
            for bend in &found {
                let Some(dir) = unit(split.free_part(bend.dir.clone())) else {
                    continue;
                };
                let slope = slack.along(eq, &at, &dir).slope(NEAR * bend.reach)?;
                let by = -slope / bend.curvature;
                climbed += 0.5 * bend.curvature * by * by;
                add(&mut way, &dir, by);
            }
            if climbed.abs() > 4.0 * (here.abs() + ROUNDING * size) {
                continue;
            }
            beyond |= found
                .first()
                .is_some_and(|b| (here - climbed) * b.curvature > 0.0);
            add(&mut step, &way, 1.0);
            kept.push((row, found));
        }
        turning = kept;
        if turning.is_empty() {
            return Ok(None);
        }
        add(&mut at, &step, 1.0);
        if largest(&step) <= SETTLED * size {
            break;
        }
    }
    let after = largest(&eq.residuals(&at)?);
    let allowed = before.max(ROUNDING * size);
    let allowed = if beyond { allowed.max(tol) } else { allowed };
    Ok((after <= allowed).then_some(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distances between points in the plane, unknown and given, and points held on lines.
    struct Plan {
        given: Vec<[f64; 2]>,
        /// Points by number, the unknown ones first, and how far apart they are.
        apart: Vec<(usize, usize, f64)>,
        /// An unknown point and the line `a x + b y = c` (`a² + b² = 1`) it is on.
        on: Vec<(usize, [f64; 3])>,
    }

    impl Plan {
        fn point(&self, x: &[f64], k: usize) -> [f64; 2] {
            match x.get(2 * k..2 * k + 2) {
                Some(p) => [p[0], p[1]],
                None => self.given[k - x.len() / 2],
            }
        }
    }

    impl Equations for Plan {
        fn residuals(&mut self, x: &[f64]) -> Result<Vec<f64>, Stopped> {
            let apart = self.apart.iter().map(|&(p, q, d)| {
                let (p, q) = (self.point(x, p), self.point(x, q));
                ((p[0] - q[0]) * (p[0] - q[0]) + (p[1] - q[1]) * (p[1] - q[1])).sqrt() - d
            });
            let on = self.on.iter().map(|&(p, [a, b, c])| {
                let p = self.point(x, p);
                a * p[0] + b * p[1] - c
            });
            Ok(on.chain(apart).collect())
        }

        /// By differences, as rough as the sketch solver's.
        fn gradients(&mut self, x: &[f64]) -> Result<Vec<Vec<f64>>, Stopped> {
            let mut out = vec![vec![0.0; x.len()]; self.on.len() + self.apart.len()];
            for c in 0..x.len() {
                let mut y = x.to_vec();
                y[c] = x[c] + 1e-6;
                let up = self.residuals(&y)?;
                y[c] = x[c] - 1e-6;
                for (row, (up, down)) in out.iter_mut().zip(up.iter().zip(self.residuals(&y)?)) {
                    row[c] = (up - down) / 2e-6;
                }
            }
            Ok(out)
        }
    }

    /// `x y = 0`: both axes solve it, and they cross where its gradient is zero.
    struct Crossing;
    impl Equations for Crossing {
        fn residuals(&mut self, x: &[f64]) -> Result<Vec<f64>, Stopped> {
            Ok(vec![x[2] - 1.0, x[2] - 1.0 + x[0] * x[1]])
        }
        fn gradients(&mut self, x: &[f64]) -> Result<Vec<Vec<f64>>, Stopped> {
            Ok(vec![vec![0.0, 0.0, 1.0], vec![x[1], x[0], 1.0]])
        }
    }

    /// A plan whose work is stopped after a number of readings.
    struct After(usize, Plan);
    impl Equations for After {
        fn residuals(&mut self, x: &[f64]) -> Result<Vec<f64>, Stopped> {
            self.0 = self.0.checked_sub(1).ok_or(Stopped)?;
            self.1.residuals(x)
        }
        fn gradients(&mut self, x: &[f64]) -> Result<Vec<Vec<f64>>, Stopped> {
            self.1.gradients(x)
        }
    }

    /// The point `along` a direction at an awkward angle and `across` it.
    fn turned(along: f64, across: f64) -> [f64; 2] {
        let (s, c) = (0.6, 0.8);
        [c * along - s * across, s * along + c * across]
    }

    fn foot(distance: f64, off: f64) -> (Plan, Vec<f64>) {
        let plan = Plan {
            given: vec![[0.0, 0.0]],
            apart: vec![(0, 1, distance)],
            on: vec![(0, [0.8, 0.6, 10.0])],
        };
        (plan, turned(10.0, off).to_vec())
    }

    fn off(x: &[f64], want: &[[f64; 2]]) -> f64 {
        largest(
            &x.iter()
                .zip(want.iter().flatten())
                .map(|(x, w)| x - w)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn the_foot_of_a_line_is_met_exactly() {
        for start in [1.4e-4, -3e-5, 4e-3] {
            let (mut plan, x) = foot(10.0, start);
            let at = settle(&mut plan, &x, 1e-9).unwrap();
            assert!(
                off(&at, &[turned(10.0, 0.0)]) < 1e-11,
                "{start}: {:e}",
                off(&at, &[turned(10.0, 0.0)])
            );
        }
    }

    /// A distance a little longer than the shortest has two solutions beside the foot, and one a
    /// little shorter has none.
    #[test]
    fn only_a_distance_at_the_end_of_its_reach_moves_the_point() {
        // 1e-4 mm beside the foot the distance is 5e-10 mm longer.
        let (mut plan, x) = foot(10.0 + 5e-10, 1e-4);
        assert_eq!(settle(&mut plan, &x, 1e-9), None);
        let (mut plan, x) = foot(10.0 + 5e-3, 0.3163);
        assert_eq!(settle(&mut plan, &x, 1e-9), None);
        let (mut plan, x) = foot(10.0 - 5e-10, 1e-5);
        let at = settle(&mut plan, &x, 1e-9).unwrap();
        assert!(off(&at, &[turned(10.0, 0.0)]) < 1e-11);
        // Too short by more: an iteration ends halfway between the line and the distance.
        let (mut plan, _) = foot(10.0 - 1e-7, 0.0);
        let x = turned(10.0 - 5e-8, 1e-5);
        assert_eq!(settle(&mut plan, &x, 1e-9), None);
    }

    /// Links stretched to their length leave more than one way across, all closed at once.
    #[test]
    fn stretched_links_lie_on_one_line() {
        let mut plan = Plan {
            given: vec![[0.0, 0.0], turned(30.0, 0.0)],
            apart: vec![
                (4, 0, 10.0),
                (0, 1, 6.0),
                (1, 2, 3.0),
                (2, 3, 7.0),
                (3, 5, 4.0),
            ],
            on: Vec::new(),
        };
        let x: Vec<f64> = [(10.0, 1e-4), (16.0, -3e-5), (19.0, 6e-5), (26.0, 2e-5)]
            .into_iter()
            .flat_map(|(a, b)| turned(a, b))
            .collect();
        let want = [10.0, 16.0, 19.0, 26.0].map(|a| turned(a, 0.0));
        let at = settle(&mut plan, &x, 1e-9).unwrap();
        assert!(off(&at, &want) < 1e-10, "{:e}", off(&at, &want));
        // Bent the way they give in to most easily, so that hardly any other way shows.
        let x: Vec<f64> = [
            (10.0, 1.7e-4),
            (16.0, 2.1e-4),
            (19.0, 1.95e-4),
            (26.0, 0.9e-4),
        ]
        .into_iter()
        .flat_map(|(a, b)| turned(a, b))
        .collect();
        let at = settle(&mut plan, &x, 1e-9).unwrap();
        assert!(off(&at, &want) < 1e-10, "{:e}", off(&at, &want));
    }

    /// What the equations leave free stays: the point the distance is from slides along its own
    /// line, parallel to the other's, and the two meet halfway.
    #[test]
    fn a_freedom_beside_it_is_kept() {
        let mut plan = Plan {
            given: Vec::new(),
            apart: vec![(0, 1, 10.0)],
            on: vec![(0, [0.8, 0.6, 0.0]), (1, [0.8, 0.6, 10.0])],
        };
        let x: Vec<f64> = [turned(0.0, 5.0), turned(10.0, 5.0 + 1e-4)].concat();
        let at = settle(&mut plan, &x, 1e-9).unwrap();
        let across: Vec<f64> = at.chunks(2).map(|p| 0.8 * p[1] - 0.6 * p[0]).collect();
        assert!((across[0] - across[1]).abs() < 1e-11, "{across:?}");
        let want = [turned(0.0, 5.0 + 5e-5), turned(10.0, 5.0 + 5e-5)];
        assert!(off(&at, &want) < 1e-9, "{:e}", off(&at, &want));
    }

    /// Independent equations, a repeated one, and one that leaves two crossing ways.
    #[test]
    fn other_equations_are_left_alone() {
        let (mut plan, x) = foot(12.0, 44.0_f64.sqrt());
        assert_eq!(settle(&mut plan, &x, 1e-9), None);
        plan.apart.push(plan.apart[0]);
        assert_eq!(settle(&mut plan, &x, 1e-9), None);

        assert_eq!(settle(&mut Crossing, &[2e-5, 1e-5, 1.0], 1e-9), None);
        assert_eq!(settle(&mut Crossing, &[1e-4, 0.0, 1.0], 1e-9), None);
    }

    #[test]
    fn poses_that_are_no_numbers_and_stopped_work_give_nothing() {
        let (mut plan, _) = foot(10.0, 0.0);
        for x in [
            [f64::NAN, 0.0],
            [f64::INFINITY, 1.0],
            [0.0, 0.0],
            [f64::MAX, 1.0],
        ] {
            assert_eq!(settle(&mut plan, &x, 1e-9), None);
        }
        assert_eq!(settle(&mut plan, &[], 1e-9), None);

        for calls in 0..12 {
            let (plan, x) = foot(10.0, 1e-4);
            assert_eq!(settle(&mut After(calls, plan), &x, 1e-9), None);
        }
    }
}
