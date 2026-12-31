//! A [`FourBar`] read from the frames of the four joints that make it, wherever it stands in
//! space, and back: where a joint's place on a link goes when one of the linkage's dimensions is
//! another ([`Seen::seats`]).
//!
//! Each link is measured between its own two joint frames, so the linkage is read the same
//! whether or not its loop closes as it stands.

use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

use crate::det::DetMath;
use crate::four_bar::{FourBar, JointRange, PINS, Pin, Side, distance};
use crate::steps::{now, rest};
use crate::vec_geom::Vec3Geom;

/// How far, radians, the axes of the four joints may be from parallel.
const PARALLEL: f64 = 1e-6;

/// One side of a joint, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// On the joint's axis.
    pub origin: Vec3,
    /// What the joint's angle is measured from and to, square to the axis.
    pub x: Vec3,
}

/// A joint of the linkage: the ground's side before the crank's and the rocker's, the crank's
/// before the coupler's, the coupler's before the rocker's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hinge {
    /// The first link's side.
    pub base: Seat,
    /// The second link's.
    pub moving: Seat,
    /// The axis the joint's value turns about.
    pub axis: Vec3,
    /// Whether the value is the second link's turn against the first, not the other way round.
    pub forward: bool,
    /// The least and the largest value, radians.
    pub range: [f64; 2],
}

/// The directions targets and pivots are given in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    /// Where they start.
    pub origin: Vec3,
    /// The first.
    pub x: Vec3,
    /// The second.
    pub y: Vec3,
    /// The third.
    pub z: Vec3,
}

/// Why the four joints are no planar four-bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoFourBar {
    /// The axis of this joint is not parallel to the crank's.
    NotParallel(Pin),
    /// Two pins of one link lie on one axis.
    NoLength,
    /// A frame or an axis has no direction, or a number is none.
    NotNumbers,
}

/// A dimension of the linkage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    /// The length of the crank.
    Crank,
    /// The length of the coupler, from the crank pin on.
    Coupler,
    /// The length of the rocker.
    Rocker,
    /// The distance between the pivots on the ground, from the crank's on.
    Ground,
    /// Where the crank's pivot is along a direction of the [`Axes`].
    CrankPivot(Vec3),
    /// Where the rocker's pivot is along one.
    RockerPivot(Vec3),
}

/// The linkage as it stands in the world.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// The linkage in its plane.
    pub linkage: FourBar,
    /// The input it stands at.
    pub input: f64,
    /// Where the plane's coordinates start.
    pub origin: Vec3,
    /// Its first direction.
    pub u: Vec3,
    /// Its second.
    pub v: Vec3,
    /// How far along the axis each joint is, as [`PINS`] orders them.
    pub heights: [f64; 4],
}

fn turned(from: Vec3, to: Vec3, about: Vec3) -> f64 {
    from.cross(to).dot(about).det_atan2(from.dot(to))
}

fn flat(p: Vec3, origin: Vec3, u: Vec3, v: Vec3) -> [f64; 2] {
    let d = p - origin;
    [d.dot(u), d.dot(v)]
}

fn heading(p: [f64; 2], q: [f64; 2]) -> f64 {
    (q[1] - p[1]).det_atan2(q[0] - p[0])
}

/// The linkage `hinges` make ([`PINS`] orders them), with the marker at `marker` on the coupler,
/// both in the world as the parts stand. `values` are the joints' values there, whole turns
/// included, and `side` is how it is assembled where that is known better than from how it stands.
pub fn read(
    hinges: &[Hinge; 4],
    marker: Vec3,
    axes: &Axes,
    values: [f64; 4],
    side: Option<Side>,
) -> Result<Seen, NoFourBar> {
    let [crank_pivot, crank_pin, rocker_pin, rocker_pivot] = hinges;
    let axis = crank_pivot.axis.normalized().ok_or(NoFourBar::NotNumbers)?;
    for (pin, hinge) in PINS.into_iter().zip(hinges) {
        let other = hinge.axis.normalized().ok_or(NoFourBar::NotNumbers)?;
        if other.cross(axis).len() > PARALLEL {
            return Err(NoFourBar::NotParallel(pin));
        }
    }
    // Seen so that the direction of the axes nearest to the joints' points at the viewer.
    let largest = [axes.z, axes.y, axes.x]
        .into_iter()
        .map(|d| d.dot(axis))
        .fold(0.0f64, |m, d| if d.abs() > m.abs() + 1e-9 { d } else { m });
    let normal = if largest < 0.0 { axis * -1.0 } else { axis };
    let across = |d: Vec3| d - normal * d.dot(normal);
    let u = [axes.x, axes.y, axes.z]
        .into_iter()
        .map(across)
        .find(|d| d.len() > 0.5)
        .and_then(Vec3::normalized)
        .ok_or(NoFourBar::NotNumbers)?;
    let v = normal.cross(u);
    let at = |p: Vec3| flat(p, axes.origin, u, v);
    let ground = [at(crank_pivot.base.origin), at(rocker_pivot.base.origin)];
    let crank = [at(crank_pivot.moving.origin), at(crank_pin.base.origin)];
    let coupler = [at(crank_pin.moving.origin), at(rocker_pin.base.origin)];
    let rocker = [at(rocker_pivot.moving.origin), at(rocker_pin.moving.origin)];
    let length = |[p, q]: [[f64; 2]; 2]| distance(p, q);
    if [crank, coupler, rocker]
        .into_iter()
        .any(|l| length(l) <= 1e-6)
    {
        return Err(NoFourBar::NoLength);
    }
    let along = |[p, q]: [[f64; 2]; 2]| heading(p, q);
    let height = |p: Vec3| (p - axes.origin).dot(normal);
    let (crank_at, coupler_at, rocker_at) = (along(crank), along(coupler), along(rocker));
    let from = at(marker);
    let from = Vec2::new(from[0] - coupler[0][0], from[1] - coupler[0][1]);
    let (s, c) = (coupler_at.det_sin(), coupler_at.det_cos());
    let stands = [
        crank_at,
        coupler_at - crank_at,
        rocker_at - coupler_at,
        rocker_at,
    ];
    let mut joints = [JointRange::default(); 4];
    for ((joint, hinge), angle) in joints.iter_mut().zip(hinges).zip(stands) {
        let own = hinge.axis.normalized().ok_or(NoFourBar::NotNumbers)?;
        let turn = if (own.dot(normal) > 0.0) == hinge.forward {
            1.0
        } else {
            -1.0
        };
        let value = turned(hinge.base.x, hinge.moving.x, normal) * turn;
        let [min, max] = hinge.range;
        *joint = JointRange {
            turn,
            offset: value - turn * angle,
            min,
            max,
        };
    }
    let mut linkage = FourBar {
        crank_pivot: ground[0],
        rocker_pivot: ground[1],
        crank: length(crank),
        coupler: length(coupler),
        rocker: length(rocker),
        marker: [from.x * c + from.y * s, from.y * c - from.x * s],
        marker_height: height(marker),
        crank_at_zero: 0.0,
        turn: joints[0].turn,
        side: Side::Left,
        joints,
    };
    // Which side the rocker pin is on, as it stands: half way between where the two links have it.
    let pin = [
        f64::midpoint(coupler[1][0], rocker[1][0]),
        f64::midpoint(coupler[1][1], rocker[1][1]),
    ];
    let (a, d) = (crank[1], ground[1]);
    let left = (d[0] - a[0]) * (pin[1] - a[1]) - (d[1] - a[1]) * (pin[0] - a[0]);
    linkage.side = side.unwrap_or(if left >= 0.0 { Side::Left } else { Side::Right });
    let [input, ..] = values;
    let Some(first) = linkage.joints.first_mut() else {
        return Err(NoFourBar::NotNumbers);
    };
    // The whole turns: each joint's value as stored where the linkage stands.
    first.offset += ((input - (first.turn * crank_at + first.offset)) / TAU).round() * TAU;
    linkage.crank_at_zero = -first.offset * first.turn;
    linkage.keep_values(input, values);
    let heights = [
        crank_pivot.base,
        crank_pin.moving,
        rocker_pin.base,
        rocker_pivot.base,
    ]
    .map(|s| height(s.origin));
    let seen = Seen {
        linkage,
        input,
        origin: axes.origin,
        u,
        v,
        heights,
    };
    if seen.linkage.is_sound() && input.is_finite() && seen.linkage.crank_at_zero.is_finite() {
        Ok(seen)
    } else {
        Err(NoFourBar::NotNumbers)
    }
}

impl Seen {
    fn normal(&self) -> Vec3 {
        self.u.cross(self.v)
    }

    /// The point of the plane at `p`, `height` along the axis, in the world.
    #[must_use]
    pub fn world(&self, p: [f64; 2], height: f64) -> Vec3 {
        self.origin + self.u * p[0] + self.v * p[1] + self.normal() * height
    }

    /// `p` in the plane, and how far off the marker's own plane it is.
    #[must_use]
    pub fn in_plane(&self, p: Vec3) -> ([f64; 2], f64) {
        (
            flat(p, self.origin, self.u, self.v),
            (p - self.origin).dot(self.normal()) - self.linkage.marker_height,
        )
    }

    /// Whether direction `d` lies in the plane of motion.
    #[must_use]
    pub fn holds(&self, d: Vec3) -> bool {
        d.normalized()
            .is_some_and(|d| d.dot(self.normal()).abs() <= PARALLEL)
    }

    /// The linkage's pins and the marker at `input`, in the world: as [`PINS`] orders them.
    #[must_use]
    pub fn drawn(&self, linkage: &FourBar, input: f64) -> ([Vec3; 4], Vec3) {
        let pose = linkage.pose(input);
        let [a, b, c, d] = self.heights;
        let pins = [
            self.world(linkage.crank_pivot, a),
            self.world(pose.crank_pin, b),
            self.world(pose.rocker_pin, c),
            self.world(linkage.rocker_pivot, d),
        ];
        (pins, self.world(pose.marker, linkage.marker_height))
    }

    /// What `dimension` measures.
    #[must_use]
    pub fn measure(&self, dimension: Dimension) -> f64 {
        let l = &self.linkage;
        let along = |p: [f64; 2], d: Vec3| (self.world(p, 0.0) - self.origin).dot(d);
        match dimension {
            Dimension::Crank => l.crank,
            Dimension::Coupler => l.coupler,
            Dimension::Rocker => l.rocker,
            Dimension::Ground => l.ground(),
            Dimension::CrankPivot(d) => along(l.crank_pivot, d),
            Dimension::RockerPivot(d) => along(l.rocker_pivot, d),
        }
    }

    /// `linkage`, read in this plane, with `dimension` at `value`: the link keeps its direction
    /// and its nearer end, a pivot moves along the direction given.
    #[must_use]
    pub fn with(&self, linkage: &FourBar, dimension: Dimension, value: f64) -> FourBar {
        let mut out = linkage.clone();
        let moved = |p: [f64; 2], d: Vec3| {
            let by = value - (self.world(p, 0.0) - self.origin).dot(d);
            [p[0] + d.dot(self.u) * by, p[1] + d.dot(self.v) * by]
        };
        match dimension {
            Dimension::Crank => out.crank = value,
            Dimension::Coupler => out.coupler = value,
            Dimension::Rocker => out.rocker = value,
            Dimension::Ground => {
                let way = heading(out.crank_pivot, out.rocker_pivot);
                out.rocker_pivot = [
                    out.crank_pivot[0] + way.det_cos() * value,
                    out.crank_pivot[1] + way.det_sin() * value,
                ];
            }
            Dimension::CrankPivot(d) => out.crank_pivot = moved(out.crank_pivot, d),
            Dimension::RockerPivot(d) => out.rocker_pivot = moved(out.rocker_pivot, d),
        }
        // A joint's angle can pass the half turn it is measured from; its value goes on from where
        // it was, as it does when the parts are read again.
        out.keep_values(self.input, self.linkage.values(self.input));
        out
    }
}

/// Which side of which joint a dimension places: the pin and whether it is the second link's side.
#[must_use]
pub fn placed_by(dimension: Dimension) -> (Pin, bool) {
    match dimension {
        Dimension::Crank => (Pin::CrankPin, false),
        Dimension::Coupler => (Pin::RockerPin, false),
        Dimension::Rocker => (Pin::RockerPin, true),
        Dimension::Ground | Dimension::RockerPivot(_) => (Pin::RockerPivot, false),
        Dimension::CrankPivot(_) => (Pin::CrankPivot, false),
    }
}

/// Where that side's origin goes in the world as the parts of `hinges` stand, for `dimension` to
/// go from `now` to `value`.
#[must_use]
pub fn placed_at(hinges: &[Hinge; 4], dimension: Dimension, now: f64, value: f64) -> Option<Vec3> {
    let [crank_pivot, crank_pin, rocker_pin, rocker_pivot] = hinges;
    let axis = crank_pivot.axis.normalized()?;
    let away = |from: Vec3, to: Vec3| {
        let d = to - from;
        (d - axis * d.dot(axis)).normalized()
    };
    let (seat, way) = match dimension {
        Dimension::Crank => (
            crank_pin.base.origin,
            away(crank_pivot.moving.origin, crank_pin.base.origin)?,
        ),
        Dimension::Coupler => (
            rocker_pin.base.origin,
            away(crank_pin.moving.origin, rocker_pin.base.origin)?,
        ),
        Dimension::Rocker => (
            rocker_pin.moving.origin,
            away(rocker_pivot.moving.origin, rocker_pin.moving.origin)?,
        ),
        Dimension::Ground => (
            rocker_pivot.base.origin,
            away(crank_pivot.base.origin, rocker_pivot.base.origin)?,
        ),
        Dimension::CrankPivot(d) => (crank_pivot.base.origin, d),
        Dimension::RockerPivot(d) => (rocker_pivot.base.origin, d),
    };
    let to = seat + way * (value - now);
    to.is_finite().then_some(to)
}

/// Linkages whose every number is a constant and a multiple of each dimension, from a few of them:
/// then the others need not be built to be known.
#[derive(Clone, Debug)]
pub struct Straight {
    first: FourBar,
    low: Vec<f64>,
    slopes: Vec<Vec<f64>>,
}

fn numbers(l: &FourBar) -> Vec<f64> {
    let mut out = vec![
        l.crank,
        l.coupler,
        l.rocker,
        l.crank_at_zero,
        l.marker_height,
    ];
    out.extend(l.crank_pivot.iter().chain(&l.rocker_pivot).chain(&l.marker));
    out.extend(l.joints.iter().flat_map(|j| [j.offset, j.min, j.max]));
    out
}

impl Straight {
    /// From `shape` at the least of `ranges`, at the largest of each, and compared with it at the
    /// largest of all, in the middle and at two places between. `None` where a linkage can't be
    /// had, or one is not where the others put it.
    pub fn new(
        ranges: &[[f64; 2]],
        shape: &mut dyn FnMut(&[f64]) -> Option<FourBar>,
    ) -> Option<Straight> {
        now(Straight::in_steps(ranges, shape))
    }

    /// [`Straight::new`] with a [`rest`] before each linkage.
    pub async fn in_steps(
        ranges: &[[f64; 2]],
        shape: &mut dyn FnMut(&[f64]) -> Option<FourBar>,
    ) -> Option<Straight> {
        let low: Vec<f64> = ranges.iter().map(|[lo, _]| *lo).collect();
        rest().await;
        let first = shape(&low)?;
        let base = numbers(&first);
        let mut slopes = Vec::with_capacity(ranges.len());
        for (i, [lo, hi]) in ranges.iter().enumerate() {
            let mut at = low.clone();
            *at.get_mut(i)? = *hi;
            rest().await;
            let there = shape(&at)?;
            if (there.turn, there.side) != (first.turn, first.side) {
                return None;
            }
            // A bound that is none on both is the same bound.
            let slope = |(a, b): (&f64, &f64)| {
                if a == b || hi <= lo {
                    0.0
                } else {
                    (a - b) / (hi - lo)
                }
            };
            slopes.push(numbers(&there).iter().zip(&base).map(slope).collect());
        }
        let straight = Straight { first, low, slopes };
        for part in [&[1.0][..], &[0.5], &[0.23, 0.71, 0.44], &[0.81, 0.17, 0.62]] {
            let at: Vec<f64> = ranges
                .iter()
                .zip(part.iter().cycle())
                .map(|([lo, hi], t)| lo + (hi - lo) * t)
                .collect();
            rest().await;
            let (made, told) = (shape(&at)?, straight.at(&at)?);
            let near = |(a, b): (&f64, &f64)| a == b || (a - b).abs() <= 1e-7 * (1.0 + b.abs());
            if !numbers(&made).iter().zip(&numbers(&told)).all(near) {
                return None;
            }
        }
        Some(straight)
    }

    /// The linkage at `values`.
    #[must_use]
    pub fn at(&self, values: &[f64]) -> Option<FourBar> {
        let mut n = numbers(&self.first);
        for ((v, lo), slope) in values.iter().zip(&self.low).zip(&self.slopes) {
            n.iter_mut()
                .zip(slope)
                .for_each(|(n, s)| *n += s * (v - lo));
        }
        let mut n = n.into_iter();
        let mut next = || n.next();
        let mut out = self.first.clone();
        (out.crank, out.coupler, out.rocker) = (next()?, next()?, next()?);
        (out.crank_at_zero, out.marker_height) = (next()?, next()?);
        (out.crank_pivot, out.rocker_pivot, out.marker) =
            ([next()?, next()?], [next()?, next()?], [next()?, next()?]);
        for j in &mut out.joints {
            (j.offset, j.min, j.max) = (next()?, next()?, next()?);
        }
        Some(out)
    }
}

#[cfg(test)]
#[path = "four_bar_read_tests.rs"]
mod tests;
