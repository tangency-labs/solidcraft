//! The sections of a solid whose top dips along a straight line or a circle over a face that need not be flat: a dish of one
//! shape across the line, measured up from the face.

use std::f64::consts::PI;

use cad_values::{Seg2, Vec2};

use crate::det::DetMath;

/// How far the solid reaches past the dish, of the dish's reach.
const PAST: f64 = 0.1;
/// How far out of the whole outline the face is read, of its reach; past it the heights run on as they came.
const READ: f64 = 0.9;
/// Sections over each half circle, past each end of a straight line, and along it.
const HALF_TURN: u32 = 8;
const PAST_END: u32 = 4;
const STRAIGHT: u32 = 8;

/// The line a dish runs along, about the origin of its plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DishedLine {
    /// From `-half` to `half` along x, the dish round over each end.
    Straight {
        /// Half its length.
        half: f64,
    },
    /// A whole circle of this radius.
    Circle {
        /// Its radius.
        radius: f64,
    },
}

/// A dish: `middle` off the face on its line and `rim` at `reach` from it, a parabola between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dish {
    /// How far to each side of its line it goes.
    pub reach: f64,
    /// How high it stands off the face there.
    pub rim: f64,
    /// How high on its line.
    pub middle: f64,
}

impl Dish {
    /// Its height where the square of the distance from its line is `square`.
    fn at(&self, square: f64) -> f64 {
        self.middle + (self.rim - self.middle) * square / (self.reach * self.reach)
    }

    /// More than its greatest height over any section of [`dished_sections`], past its rim too.
    #[must_use]
    pub fn most(&self) -> f64 {
        self.at(2.5 * self.reach * self.reach)
    }
}

/// One section: a closed outline over `across` (unit, in the plane) and up, from `origin` in the plane.
#[derive(Clone, Debug)]
pub struct DishedSection {
    /// Where it stands on the line, in the plane.
    pub origin: [f64; 2],
    /// Its way across the line.
    pub across: [f64; 2],
    /// Its outline, closed.
    pub outline: Vec<Seg2>,
}

/// The sections, in order, of the solids that together fill the space under `dish` along `line`, down through the face:
/// one for a straight line, two halves for a circle. `face` is the face's height off the plane at a place in it.
/// `None` where the face is not found, or the dish of a circle reaches its middle.
#[must_use]
pub fn dished_sections(
    line: DishedLine,
    dish: &Dish,
    face: &dyn Fn([f64; 2]) -> Option<f64>,
) -> Option<Vec<Vec<DishedSection>>> {
    let (extent, past) = match line {
        DishedLine::Straight { half } => (half, PAST * dish.reach),
        DishedLine::Circle { radius } => {
            (radius, (PAST * dish.reach).min((radius - dish.reach) / 2.0))
        }
    };
    if !(dish.reach > 0.0 && past > 0.0 && extent > 0.0) {
        return None;
    }
    let middle = face([0.0; 2])?;
    let read = READ * (extent + dish.reach);
    // past where it is read: on the parabola through the middle, half way out and there
    let face = |p: [f64; 2]| {
        let t = (p[0] * p[0] + p[1] * p[1]).sqrt() / read;
        if t <= 1.0 {
            return face(p);
        }
        let near = |of: f64| face([p[0] * of / t, p[1] * of / t]).map(|h| h - middle);
        let (half, whole) = (near(0.5)?, near(1.0)?);
        Some(middle + (4.0 * half - whole) * t + (2.0 * whole - 4.0 * half) * t * t)
    };
    let wide = dish.reach + past;
    // the top over -wide to wide: the cubic through four heights
    let top = |origin: [f64; 2], across: [f64; 2], beyond: f64| {
        let height = |s: f64| {
            Some(
                face([origin[0] + s * across[0], origin[1] + s * across[1]])?
                    + dish.at(beyond * beyond + s * s),
            )
        };
        let q = [
            height(-wide)?,
            height(-wide / 3.0)?,
            height(wide / 3.0)?,
            height(wide)?,
        ];
        let inner = |a: f64, b: f64, c: f64, d: f64| (18.0 * b - 5.0 * a - 9.0 * c + 2.0 * d) / 6.0;
        Some([
            q[0],
            inner(q[0], q[1], q[2], q[3]),
            inner(q[3], q[2], q[1], q[0]),
            q[3],
        ])
    };
    let mut parts = Vec::new();
    match line {
        DishedLine::Straight { half } => {
            let step = |k: u32, of: u32| f64::from(k) / f64::from(of);
            let before = (0..=PAST_END).map(|k| -half - wide * (1.0 - step(k, PAST_END)));
            let along = (1..=STRAIGHT).map(|k| half * (2.0 * step(k, STRAIGHT) - 1.0));
            let after = (1..=PAST_END).map(|k| half + wide * step(k, PAST_END));
            let one = before.chain(along).chain(after).map(|x| {
                let (origin, across) = ([x, 0.0], [0.0, 1.0]);
                Some((
                    origin,
                    across,
                    top(origin, across, (x.abs() - half).max(0.0))?,
                ))
            });
            parts.push(one.collect::<Option<Vec<_>>>()?);
        }
        DishedLine::Circle { radius } => {
            for from in [0.0, PI] {
                let one = (0..=HALF_TURN).map(|k| {
                    let turn = from + PI * f64::from(k) / f64::from(HALF_TURN);
                    let across = [turn.det_cos(), turn.det_sin()];
                    let origin = [radius * across[0], radius * across[1]];
                    Some((origin, across, top(origin, across, 0.0)?))
                });
                parts.push(one.collect::<Option<Vec<_>>>()?);
            }
        }
    }
    // one level floor, under the face everywhere
    let lowest = parts
        .iter()
        .flatten()
        .flat_map(|(_, _, q)| q)
        .copied()
        .fold(f64::INFINITY, f64::min);
    let floor = lowest - dish.most() - dish.reach;
    let section = |(origin, across, q): ([f64; 2], [f64; 2], [f64; 4])| {
        let feet = [Vec2::new(-wide, floor), Vec2::new(wide, floor)];
        let p = [
            Vec2::new(-wide, q[0]),
            Vec2::new(-wide / 3.0, q[1]),
            Vec2::new(wide / 3.0, q[2]),
            Vec2::new(wide, q[3]),
        ];
        let outline = vec![
            Seg2::Line {
                a: feet[0],
                b: feet[1],
            },
            Seg2::Line {
                a: feet[1],
                b: p[3],
            },
            Seg2::Cubic {
                p0: p[3],
                p1: p[2],
                p2: p[1],
                p3: p[0],
            },
            Seg2::Line {
                a: p[0],
                b: feet[0],
            },
        ];
        DishedSection {
            origin,
            across,
            outline,
        }
    };
    Some(
        parts
            .into_iter()
            .map(|part| part.into_iter().map(section).collect())
            .collect(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// The top's height at `t`, 0 at the far side (-wide) to 1.
    fn top(section: &DishedSection, t: f64) -> f64 {
        let Seg2::Cubic { p0, p1, p2, p3 } = section.outline[2] else {
            panic!("the top is a cubic")
        };
        let u = 1.0 - t;
        t * t * t * p0.y + 3.0 * t * t * u * p1.y + 3.0 * t * u * u * p2.y + u * u * u * p3.y
    }

    /// W15: a dish 1 to each side, 0.4 high at its rim and 0.1 on its line, the solid 1.1 to each side. On a circle of 3 over
    /// a flat face each section is 0.1 high in its middle and 0.1 + 0.3 x 1.21 = 0.463 at its sides, the halves meeting at both
    /// ends. Along a line of 2 x 5 over the parabola z = -0.01 (x² + y²): 0.1 in the middle, at x = 5 the face 0.25 lower, and
    /// at the end x = 6.1, past the 5.4 the face is read to, 0.1 + 0.3 x 1.21 - 0.01 x 37.21 = 0.0909.
    #[test]
    fn a_dish_follows_its_line_and_the_face_under_it_w15() {
        let dish = Dish {
            reach: 1.0,
            rim: 0.4,
            middle: 0.1,
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} for {b}");
        let halves =
            dished_sections(DishedLine::Circle { radius: 3.0 }, &dish, &|_| Some(0.0)).unwrap();
        assert_eq!(halves.iter().map(Vec::len).collect::<Vec<_>>(), [9, 9]);
        for section in halves.iter().flatten() {
            near(top(section, 0.5), 0.1);
            near(top(section, 0.0), 0.463);
            near(top(section, 1.0), 0.463);
        }
        for (a, b) in [
            (&halves[0][8], &halves[1][0]),
            (&halves[1][8], &halves[0][0]),
        ] {
            near(a.origin[0], b.origin[0]);
            near(a.origin[1], b.origin[1]);
        }
        let bowl = |p: [f64; 2]| {
            let square = p[0] * p[0] + p[1] * p[1];
            (square <= 5.41 * 5.41).then_some(-0.01 * square)
        };
        let line = dished_sections(DishedLine::Straight { half: 5.0 }, &dish, &bowl).unwrap();
        assert_eq!(line.iter().map(Vec::len).collect::<Vec<_>>(), [17]);
        near(top(&line[0][8], 0.5), 0.1);
        near(top(&line[0][12], 0.5), 0.1 - 0.25);
        near(top(&line[0][16], 0.5), 0.0909);
        assert!(dish.most() > 0.1 + 0.3 * 2.42);
        // no face there, and a circle its dish fills
        assert!(dished_sections(DishedLine::Straight { half: 5.0 }, &dish, &|_| None).is_none());
        assert!(
            dished_sections(DishedLine::Circle { radius: 1.0 }, &dish, &|_| Some(0.0)).is_none()
        );
    }
}
