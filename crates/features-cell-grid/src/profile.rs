//! The planar profile the planner works on: segments ([`Seg2`]), closed loops of them
//! ([`Loop2`]) and regions ([`Region2`]), on the planner's own [`Vec2`]. They mirror the record's
//! profile field for field ([`crate::convert`]); the planner's points compute with [`Vec2`]'s
//! arithmetic.

use crate::vec::{Vec2, det};

/// The highest degree a [`Seg2::Bezier`] takes.
pub const MAX_BEZIER_DEGREE: usize = 9;

/// Control points a [`Seg2::Bezier`] carries: its highest degree plus one (the tail unused).
pub const MAX_BEZIER_CTRL: usize = MAX_BEZIER_DEGREE + 1;

/// One boundary segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg2 {
    /// The line from `a` to `b`.
    Line {
        /// Its start.
        a: Vec2,
        /// Its end.
        b: Vec2,
    },
    /// The circular arc about `center` of `radius`, from angle `start` turning `sweep` (radians,
    /// anticlockwise positive).
    Arc {
        /// Its centre.
        center: Vec2,
        /// Its radius.
        radius: f64,
        /// Its start angle.
        start: f64,
        /// Its turn.
        sweep: f64,
    },
    /// A cubic Bézier.
    Cubic {
        /// Its start.
        p0: Vec2,
        /// Its first control point.
        p1: Vec2,
        /// Its second control point.
        p2: Vec2,
        /// Its end.
        p3: Vec2,
    },
    /// A rational quadratic from `a` to `b` pulled toward `apex` with weight `w`.
    Conic {
        /// Its start.
        a: Vec2,
        /// Its apex.
        apex: Vec2,
        /// Its end.
        b: Vec2,
        /// Its weight.
        w: f64,
    },
    /// A Bézier of degree `n` on `p[0..=n]`.
    Bezier {
        /// Its degree.
        n: u8,
        /// Its control points.
        p: [Vec2; MAX_BEZIER_CTRL],
    },
}

/// The unit vector at `angle`.
fn unit(angle: f64) -> Vec2 {
    Vec2::new(det::cos(angle), det::sin(angle))
}

impl Seg2 {
    /// Where it starts.
    #[must_use]
    pub fn start(&self) -> Vec2 {
        match *self {
            Seg2::Line { a, .. } | Seg2::Conic { a, .. } => a,
            Seg2::Arc { center, radius, start, .. } => center + unit(start) * radius,
            Seg2::Cubic { p0, .. } => p0,
            Seg2::Bezier { p, .. } => p[0],
        }
    }

    /// Where it ends.
    #[must_use]
    pub fn end(&self) -> Vec2 {
        match *self {
            Seg2::Line { b, .. } | Seg2::Conic { b, .. } => b,
            Seg2::Arc { center, radius, start, sweep } => center + unit(start + sweep) * radius,
            Seg2::Cubic { p3, .. } => p3,
            Seg2::Bezier { n, p } => p.get(usize::from(n)).copied().unwrap_or(Vec2::UNDEF),
        }
    }
}

/// A closed loop of segments, each starting where the one before ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loop2 {
    /// The segments in order.
    pub segs: Vec<Seg2>,
}

impl Loop2 {
    /// Whether each segment ends within `tol` of where the next starts, round the loop.
    #[must_use]
    pub fn is_closed(&self, tol: f64) -> bool {
        !self.segs.is_empty() && self.segs.iter().zip(self.segs.iter().cycle().skip(1)).all(|(a, b)| a.end().distance(b.start()) <= tol)
    }
}

/// A planar region: its outer loop (counter-clockwise) less its holes (clockwise).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region2 {
    /// The outer loop.
    pub outer: Loop2,
    /// The holes.
    pub holes: Vec<Loop2>,
}

/// `a × b`, the z of the cross product of two plane vectors.
#[must_use]
pub fn cross2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}
