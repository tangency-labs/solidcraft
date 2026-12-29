//! Stretch's plan: every number the operation needs, from the body's box, the direction, the cut
//! and the distance. The cut planes; how deep a band behind the cut to try; the lengthening (the
//! band doubled, then scaled once); the shrink's slab and move; the search for the longest
//! shrink that builds; and the sketch-plane and axis helpers Edit sketch and threads use. Plain
//! values only: [`crate::ops`] cuts, maps and joins the body with them.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests, kept as written

use solidcraft_kernel::PrismCrossing as Crossing;
use solidcraft_math::Vec3;
use solidcraft_math::prelude::*;

fn arr(v: Vec3) -> [f64; 3] {
    v.into()
}

/// How far from square or parallel a face may be and still count as a wall or a cap (one less
/// the cosine).
pub const SQUARE: f64 = 1e-9;
/// Halvings of the search for the longest shrink that builds, when a shrink is refused.
pub const SHRINK_SEARCH_STEPS: usize = 12;
/// The most one pass lengthens the band behind the cut by (its new length over its old one):
/// scaling a band scales its edges' tolerances with it, so a long stretch doubles the band first.
pub const MAX_LENGTHEN: f64 = 8.0;
/// The thinnest slab a stretch cuts out to check or lengthen, in mm (a micron): the kernel cannot
/// cut one much thinner, and none thinner hides a detail the stretch would change.
pub const THINNEST: f64 = 1e-3;

/// An affine map, column-major as `solidcraft_kernel::ops::transform_matrix` takes it: columns 0
/// to 2 the images of x, y and z, column 3 the translation, the last row `(0, 0, 0, 1)`.
pub type Matrix = [[f64; 4]; 4];

/// Why a stretch is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The direction has no length, or a number is not finite.
    Argument,
    /// The cut plane does not cross the body.
    Misses,
    /// A face crossing the band or slab is not a wall along the direction: what it is and a
    /// point on it.
    Crosses {
        /// What crosses.
        crossing: Crossing,
        /// A point on it.
        at: [f64; 3],
    },
    /// A shrink that takes out everything in front of the cut plane: the shrink and how deep the
    /// body is in front of the plane.
    TooDeep {
        /// The shrink asked for.
        shrink: f64,
        /// How far the body reaches in front of the cut plane.
        room: f64,
    },
}

/// A plane a body is cut by: through `origin`, its axes `u` and `v`. Its normal `u × v` is the
/// stretch direction, so the body's part "behind" it is the part that stays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutPlane {
    /// A point of the plane, near the body.
    pub origin: [f64; 3],
    /// Its first unit axis.
    pub u: [f64; 3],
    /// Its second unit axis.
    pub v: [f64; 3],
    /// Its level along the direction.
    pub level: f64,
}

/// A lengthening: the band from `base` to `cut` doubled by joining it to a copy of itself moved
/// by each of `doublings` in turn, then scaled by `scale` (at most [`MAX_LENGTHEN`]) to reach the
/// cut plus the distance; the part ahead of `cut` moved by `shift`, the part behind `base` kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Lengthen {
    /// The band's far side.
    pub base: CutPlane,
    /// The cut plane.
    pub cut: CutPlane,
    /// The moves of the band's copy at each doubling, its length so far along the direction.
    pub doublings: Vec<Matrix>,
    /// The doubled band's map: a scale along the direction about `base`.
    pub scale: Matrix,
    /// The map of the part ahead of the cut.
    pub shift: Matrix,
}

/// A straight fill: the body cut at `cut`, the part ahead moved by `shift`, and the gap filled
/// with the body's section at `cut` drawn straight along the direction for `length`, so a face
/// that slopes or curves across the cut gets a straight piece in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    /// The cut plane.
    pub cut: CutPlane,
    /// How far the section is drawn: the distance.
    pub length: f64,
    /// The map of the part ahead of the cut.
    pub shift: Matrix,
}

/// A shrink's work: the slab from `cut` to `far` that is taken out, and the move of the part
/// ahead of `far` back onto `cut`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shrink {
    /// The cut plane.
    pub cut: CutPlane,
    /// The slab's far side.
    pub far: CutPlane,
    /// The map of the part ahead of `far`.
    pub shift: Matrix,
}

/// One stretch of one body, worked out from its box: where it cuts, how far, and every plane
/// and map the operation needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    n: Vec3,
    u: Vec3,
    v: Vec3,
    centre: Vec3,
    lo: f64,
    hi: f64,
    level: f64,
    distance: f64,
    eps: f64,
}

impl Stretch {
    /// The stretch of a body whose box is `min` to `max`, by `distance` along `normal` at the
    /// plane through `at`.
    ///
    /// # Errors
    /// A refusal for a direction with no length, numbers not finite, or a plane that does not
    /// cross the box.
    pub fn of_box(min: [f64; 3], max: [f64; 3], at: [f64; 3], normal: [f64; 3], distance: f64) -> Result<Stretch, Refusal> {
        let finite = |p: [f64; 3]| p.iter().all(|c| c.is_finite());
        if !(finite(min) && finite(max) && finite(at) && finite(normal) && distance.is_finite()) {
            return Err(Refusal::Argument);
        }
        let n = Vec3::from(normal).unitized().ok_or(Refusal::Argument)?;
        let (min, max) = (Vec3::from(min), Vec3::from(max));
        let corners = (0..8).map(|i| {
            Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z }).dot(n)
        });
        let (lo, hi) = corners.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), c| (l.min(c), h.max(c)));
        let size = hi - lo;
        if !(size.is_finite() && size > 0.0) {
            return Err(Refusal::Misses);
        }
        let eps = (size * 1e-9).max(1e-9);
        let level = Vec3::from(at).dot(n);
        if !(level > lo + eps && level < hi - eps) {
            return Err(Refusal::Misses);
        }
        // The plane's axes: x the world axis n is least along made square to n, y = n × x,
        // so that x × y = n.
        let pick = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else if n.y.abs() <= n.z.abs() {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let u = (pick - n * pick.dot(n)).unitized().ok_or(Refusal::Argument)?;
        let v = n.cross(u);
        let centre = (min + max) * 0.5;
        Ok(Stretch { n, u, v, centre, lo, hi, level, distance, eps })
    }

    /// Whether the distance is too small to change the body: it stays as it is.
    #[must_use]
    pub fn is_nothing(&self) -> bool {
        self.distance.abs() <= self.eps
    }

    /// Whether the stretch lengthens the body (a positive distance); else it shrinks it.
    #[must_use]
    pub fn grows(&self) -> bool {
        self.distance > 0.0
    }

    /// The tolerance the band's caps are read with: the body's size along the direction times
    /// 10⁻⁹, at least 10⁻⁹.
    #[must_use]
    pub fn eps(&self) -> f64 {
        self.eps
    }

    /// The direction, unit.
    #[must_use]
    pub fn direction(&self) -> [f64; 3] {
        arr(self.n)
    }

    /// The plane square to the direction at `level` along it.
    #[must_use]
    pub fn plane(&self, level: f64) -> CutPlane {
        let origin = self.centre + self.n * (level - self.centre.dot(self.n));
        CutPlane { origin: arr(origin), u: arr(self.u), v: arr(self.v), level }
    }

    /// The cut plane.
    #[must_use]
    pub fn cut(&self) -> CutPlane {
        self.plane(self.level)
    }

    /// The depths of band to try behind the cut, deepest first: half the body behind the cut,
    /// halved each time down to a thousandth of the body's size (at least [`THINNEST`]), whichever is
    /// deeper; each with the band's far side. None when the cut is within twice [`THINNEST`] of the
    /// side that stays.
    #[must_use]
    pub fn band_depths(&self) -> Vec<(f64, CutPlane)> {
        let behind = self.level - self.lo;
        if !(behind / 2.0 >= THINNEST) {
            return Vec::new();
        }
        let thinnest = ((self.hi - self.lo) * 1e-3).max(THINNEST).min(behind / 2.0);
        let mut depth = behind / 2.0;
        let mut out = Vec::new();
        loop {
            out.push((depth, self.plane(self.level - depth)));
            if depth <= thinnest || out.len() > 64 {
                return out;
            }
            depth = (depth / 2.0).max(thinnest);
        }
    }

    /// The lengthening of a band `depth` deep behind the cut by the distance: the band doubled
    /// until it is within [`MAX_LENGTHEN`] of its new length, then scaled once, so however thin
    /// the band and long the stretch, it takes a few joins and one scale. `None` for a shrink.
    #[must_use]
    pub fn lengthen(&self, depth: f64) -> Option<Lengthen> {
        if !self.grows() || !(depth > 0.0) {
            return None;
        }
        let base = self.level - depth;
        let total = depth + self.distance;
        let mut length = depth;
        let mut doublings = Vec::new();
        while length * MAX_LENGTHEN < total && doublings.len() < 64 {
            doublings.push(translation(self.n * length));
            length *= 2.0;
        }
        Some(Lengthen {
            base: self.plane(base),
            cut: self.cut(),
            doublings,
            scale: scale_along(self.n, base, total / length),
            shift: translation(self.n * self.distance),
        })
    }

    /// The straight fill of a lengthening (see [`Fill`]). `None` for a shrink.
    #[must_use]
    pub fn fill(&self) -> Option<Fill> {
        self.grows().then(|| Fill { cut: self.cut(), length: self.distance, shift: translation(self.n * self.distance) })
    }

    /// A shrink's slab and move.
    ///
    /// # Errors
    /// [`Refusal::TooDeep`] when the shrink takes out everything in front of the cut plane.
    pub fn shrink(&self) -> Result<Shrink, Refusal> {
        let shrink = -self.distance;
        if !(self.level + shrink < self.hi - THINNEST.max(self.eps)) {
            return Err(Refusal::TooDeep { shrink, room: self.hi - self.level });
        }
        Ok(Shrink { cut: self.cut(), far: self.plane(self.level + shrink), shift: translation(self.n * -shrink) })
    }

    /// Whether a shrink is thinner than [`THINNEST`]: its slab is too thin to cut out and check,
    /// and too thin to hide a detail it would change, so it is made unchecked.
    #[must_use]
    pub fn is_thin_shrink(&self) -> bool {
        !self.grows() && -self.distance < THINNEST
    }

    /// The search for the longest shrink that builds, as the shrink is refused.
    #[must_use]
    pub fn shrink_search(&self) -> ShrinkSearch {
        ShrinkSearch { good: 0.0, bad: (-self.distance).max(0.0), steps: 0 }
    }
}

/// The bisection for the longest shrink whose slab is a prism: ask [`ShrinkSearch::next`] for
/// a shrink to try, tell [`ShrinkSearch::found`] whether its slab is one, until `next` gives
/// `None`; [`ShrinkSearch::most`] is then the longest found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShrinkSearch {
    good: f64,
    bad: f64,
    steps: usize,
}

impl ShrinkSearch {
    /// The next shrink to try and its slab's far side, `None` when the search is done.
    #[must_use]
    pub fn next(&self, stretch: &Stretch) -> Option<(f64, CutPlane)> {
        (self.steps < SHRINK_SEARCH_STEPS).then(|| {
            let mid = (self.good + self.bad) / 2.0;
            (mid, stretch.plane(stretch.level + mid))
        })
    }

    /// Records whether the slab of the shrink [`ShrinkSearch::next`] gave is a prism.
    pub fn found(&mut self, fits: bool) {
        let mid = (self.good + self.bad) / 2.0;
        if fits {
            self.good = mid;
        } else {
            self.bad = mid;
        }
        self.steps += 1;
    }

    /// The longest shrink found to build.
    #[must_use]
    pub fn most(&self) -> f64 {
        self.good
    }
}

/// How a sketch plane with unit normal `plane_normal` lies to a stretch along `normal`: the
/// stretch runs in its plane, along its normal (with the normal or against it), or neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lies {
    /// The stretch runs in the plane.
    InPlane,
    /// The stretch runs along the plane's normal; `true` with it, `false` against it.
    Along(bool),
    /// Neither.
    Oblique,
}

/// How the plane with normal `plane_normal` lies to a stretch along `normal` ([`Lies`]).
#[must_use]
pub fn plane_lies(plane_normal: [f64; 3], normal: [f64; 3]) -> Lies {
    let (Some(p), Some(n)) = (Vec3::from(plane_normal).unitized(), Vec3::from(normal).unitized()) else {
        return Lies::Oblique;
    };
    let c = p.dot(n);
    if 1.0 - c.abs() < SQUARE {
        Lies::Along(c > 0.0)
    } else if c.abs() <= SQUARE {
        Lies::InPlane
    } else {
        Lies::Oblique
    }
}

/// A sketch plane: its origin and unit axes, a 2D point `[x, y]` on it being
/// `origin + x·x_axis + y·y_axis`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SketchPlane {
    /// Its origin.
    pub origin: [f64; 3],
    /// Its x axis.
    pub x_axis: [f64; 3],
    /// Its y axis.
    pub y_axis: [f64; 3],
}

impl SketchPlane {
    fn world(&self, p: [f64; 2]) -> Vec3 {
        Vec3::from(self.origin) + Vec3::from(self.x_axis) * p[0] + Vec3::from(self.y_axis) * p[1]
    }

    /// How far the sketch point `p` stands past the cut plane through `cut` along `normal`
    /// (negative behind it): the side of the cut it is on.
    #[must_use]
    pub fn past_cut(&self, p: [f64; 2], cut: [f64; 3], normal: [f64; 3]) -> f64 {
        let n = Vec3::from(normal).unitized().unwrap_or(Vec3::Z);
        (self.world(p) - Vec3::from(cut)).dot(n)
    }

    /// The sketch point `p` moved `distance` along `normal` (a direction in the plane).
    #[must_use]
    pub fn moved(&self, p: [f64; 2], normal: [f64; 3], distance: f64) -> [f64; 2] {
        let n = Vec3::from(normal).unitized().unwrap_or(Vec3::Z);
        [p[0] + n.dot(Vec3::from(self.x_axis)) * distance, p[1] + n.dot(Vec3::from(self.y_axis)) * distance]
    }

    /// How the segment from sketch point `a` to `b` runs to `normal`: `Some(true)` along it,
    /// `Some(false)` square to it, `None` neither or a segment of no length.
    #[must_use]
    pub fn runs(&self, a: [f64; 2], b: [f64; 2], normal: [f64; 3]) -> Option<bool> {
        let d = (self.world(b) - self.world(a)).unitized()?;
        let c = d.dot(Vec3::from(normal).unitized().unwrap_or(Vec3::Z)).abs();
        if c > 1.0 - SQUARE {
            Some(true)
        } else if c < SQUARE {
            Some(false)
        } else {
            None
        }
    }
}

/// Whether two bodies are the same part to a millionth of its size: their boxes' corners within
/// a millionth of `b`'s diagonal (at least 1) and their volumes within a millionth of `b`'s.
#[must_use]
pub fn same_part(a: ([f64; 3], [f64; 3], f64), b: ([f64; 3], [f64; 3], f64)) -> bool {
    let (a_lo, a_hi, a_vol) = a;
    let (b_lo, b_hi, b_vol) = b;
    let size = (Vec3::from(b_hi) - Vec3::from(b_lo)).length().max(1.0);
    let near = |p: [f64; 3], q: [f64; 3]| (Vec3::from(p) - Vec3::from(q)).length() <= size * 1e-6;
    near(a_lo, b_lo) && near(a_hi, b_hi) && (a_vol - b_vol).abs() <= b_vol.abs() * 1e-6
}

/// A point on the cut plane of a stretch along `normal`: `at` along the unit normal from the
/// picked face point `from`, or with no face, from the side that stays put: `low`, the body's
/// least level along the normal. `None` for a direction with no length.
#[must_use]
pub fn cut_point(normal: [f64; 3], from: Option<[f64; 3]>, low: f64, at: f64) -> Option<[f64; 3]> {
    let n = Vec3::from(normal).unitized()?;
    let base = from.map_or(low, |p| Vec3::from(p).dot(n));
    Some(arr(n * (base + at)))
}

/// Where a straight feature on a stretched body goes (a cosmetic thread's axis): the axis
/// through `point` along unit `axis`, used from `start` to `end` along it, after the stretch at
/// the plane through `at` along `normal` by `distance`. Each end moves as the body does there:
/// beyond the cut by the distance; for a shrink, an end in the slab taken out onto the cut.
/// Both ends moving alike, the axis moves; running along the normal, an end that moves
/// differently lengthens or shortens it; anything else stays where it is.
#[must_use]
pub fn moved_axis(point: [f64; 3], axis: [f64; 3], start: f64, end: f64, at: [f64; 3], normal: [f64; 3], distance: f64) -> ([f64; 3], f64, f64) {
    let Some(n) = Vec3::from(normal).unitized() else {
        return (point, start, end);
    };
    let (p, a) = (Vec3::from(point), Vec3::from(axis));
    let level = Vec3::from(at).dot(n);
    // How far the body moves along the normal at parameter `t`.
    let shift = |t: f64| {
        let x = (p + a * t).dot(n);
        if !(x > level) {
            0.0
        } else if distance >= 0.0 || x >= level - distance {
            distance
        } else {
            level - x
        }
    };
    let (s, e) = (shift(start), shift(end));
    if s == e {
        return (arr(p + n * s), start, end);
    }
    let along = a.dot(n);
    if (along.abs() - 1.0).abs() > SQUARE {
        return (point, start, end);
    }
    (point, start + s * along, end + e * along)
}

/// The scale by `k` along unit `n` about the plane at level `base` along it.
fn scale_along(n: Vec3, base: f64, k: f64) -> Matrix {
    let n = [n.x, n.y, n.z];
    let mut m = [[0.0; 4]; 4];
    for (j, (row, nj)) in m.iter_mut().zip(n).enumerate() {
        for (i, (cell, ni)) in row.iter_mut().zip(n).enumerate() {
            *cell = if i == j { 1.0 } else { 0.0 } + (k - 1.0) * ni * nj;
        }
    }
    for (cell, ni) in m[3].iter_mut().zip(n) {
        *cell = -(k - 1.0) * ni * base;
    }
    m[3][3] = 1.0;
    m
}

/// The move by `t`.
fn translation(t: Vec3) -> Matrix {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [t.x, t.y, t.z, 1.0]]
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
