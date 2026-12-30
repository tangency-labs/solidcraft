//! A distance that runs along a direction from one value to others (solidcraft#40206): the
//! values a caller gives at positions between 0 and 1 ([`Stations`]), and those positions placed
//! in space ([`DistanceAlong`]).
//!
//! Upstream: none (not in SMLib).
//!
//! Between two stations the distance is one polynomial of the position ([`Law`]): straight, or,
//! where the caller asks for a smooth course, the monotone cubic with Fritsch and Butland's
//! slopes ([`monotone_slope`]), which has one slope on both sides of a station and never leaves
//! the range of its two values. An offset is built on one [`Law`] a face, so a face is cut at the
//! stations it crosses ([`DistanceAlong::cuts`]) and each part takes the law of its own stretch
//! ([`DistanceAlong::law_over`]).
//!
//! Deviations: no upstream counterpart.

use super::sheets::Law;
use crate::error::{Result, SolidError};
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::gordon::monotone_slope;
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::construction::distance_along";

/// The most stations a distance runs through.
pub const MOST_STATIONS: usize = 64;

/// Why the positions and distances given make no course ([`Stations::new`]); `index` is the
/// station's place in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationsRefusal {
    /// Fewer than two stations: a start and an end are needed.
    TooFew,
    /// More than [`MOST_STATIONS`].
    TooMany,
    /// A position or distance that is not finite.
    NotFinite {
        /// The station.
        index: usize,
    },
    /// The first position is not 0, or the last not 1.
    EndMissing {
        /// The station.
        index: usize,
    },
    /// A position not past the one before it.
    NotIncreasing {
        /// The station.
        index: usize,
    },
}

/// Distances at positions from 0 to 1, and how the distance runs between them.
#[derive(Debug, Clone, PartialEq)]
pub struct Stations {
    positions: Vec<f64>,
    distances: Vec<f64>,
    smooth: bool,
}

impl Stations {
    /// The course through `at`, each a position and the distance there: positions from 0 up to
    /// 1, each past the one before; straight between them, or `smooth`.
    ///
    /// # Errors
    ///
    /// [`StationsRefusal`], naming the station.
    pub fn new(at: &[[f64; 2]], smooth: bool) -> core::result::Result<Self, StationsRefusal> {
        if at.len() < 2 {
            return Err(StationsRefusal::TooFew);
        }
        if at.len() > MOST_STATIONS {
            return Err(StationsRefusal::TooMany);
        }
        let mut before: Option<f64> = None;
        for (index, &[t, d]) in at.iter().enumerate() {
            if !(t.is_finite() && d.is_finite()) {
                return Err(StationsRefusal::NotFinite { index });
            }
            match before {
                None if t != 0.0 => return Err(StationsRefusal::EndMissing { index }),
                Some(b) if t <= b => return Err(StationsRefusal::NotIncreasing { index }),
                _ => {}
            }
            before = Some(t);
        }
        if before != Some(1.0) {
            return Err(StationsRefusal::EndMissing {
                index: at.len().saturating_sub(1),
            });
        }
        Ok(Self {
            positions: at.iter().map(|&[t, _]| t).collect(),
            distances: at.iter().map(|&[_, d]| d).collect(),
            smooth,
        })
    }

    /// The one distance of stations that all have it.
    #[must_use]
    pub fn constant(&self) -> Option<f64> {
        let first = self.distances.first().copied()?;
        self.distances.iter().all(|&d| d == first).then_some(first)
    }

    /// The largest distance in either sense.
    #[must_use]
    pub fn largest(&self) -> f64 {
        self.distances.iter().fold(0.0, |m, d| m.max(d.abs()))
    }

    /// Each position with its distance, as [`Stations::new`] took them.
    #[must_use]
    pub fn list(&self) -> Vec<[f64; 2]> {
        self.positions
            .iter()
            .zip(&self.distances)
            .map(|(&t, &d)| [t, d])
            .collect()
    }

    /// Whether the distance changes smoothly between the stations.
    #[must_use]
    pub fn is_smooth(&self) -> bool {
        self.smooth
    }

    /// The stretch between two stations that holds the position `t`, by the index of its first
    /// station: the first one before all of them, the last one past them.
    fn stretch(&self, t: f64) -> usize {
        let inner = self.positions.len().saturating_sub(2);
        self.positions
            .iter()
            .skip(1)
            .take(inner)
            .filter(|&&p| t > p)
            .count()
    }

    /// The ends of stretch `i` and the coefficients of its polynomial of `s`, 0 at its first
    /// station and 1 at its second.
    fn piece(&self, i: usize) -> Result<([f64; 2], [f64; 4])> {
        let at = |j: usize| match (self.positions.get(j), self.distances.get(j)) {
            (Some(&t), Some(&d)) => Ok((t, d)),
            _ => Err(SolidError::invalid_input(OP, "a station past the last")),
        };
        let ((t0, d0), (t1, d1)) = (at(i)?, at(i + 1)?);
        let rise = d1 - d0;
        if !self.smooth || self.positions.len() == 2 {
            return Ok(([t0, t1], [d0, rise, 0.0, 0.0]));
        }
        let h = t1 - t0;
        let m0 = h * monotone_slope(&self.positions, &self.distances, i)?;
        let m1 = h * monotone_slope(&self.positions, &self.distances, i + 1)?;
        Ok((
            [t0, t1],
            [d0, m0, 3.0 * rise - (2.0 * m0 + m1), (m0 + m1) - 2.0 * rise],
        ))
    }

    /// The ends and coefficients ([`Stations::piece`]) of the stretch that holds the position `t`.
    ///
    /// # Errors
    ///
    /// None for stations [`Stations::new`] made.
    pub(super) fn piece_at(&self, t: f64) -> Result<([f64; 2], [f64; 4])> {
        self.piece(self.stretch(t))
    }

    /// The distance at the position `t`; before 0 and past 1 the one at that end.
    ///
    /// # Errors
    ///
    /// None for stations [`Stations::new`] made.
    pub fn at(&self, t: f64) -> Result<f64> {
        let t = t.clamp(0.0, 1.0);
        let ([t0, t1], c) = self.piece_at(t)?;
        let s = (t - t0) / (t1 - t0);
        Ok(c.iter().rev().fold(0.0, |acc, &c| acc.mul_add(s, c)))
    }
}

/// [`Stations`] placed in space: position 0 at one point, 1 at another, every point's position
/// its height between the two along the line through them. Before the first and past the second
/// the distance keeps the value it has there.
#[derive(Debug, Clone, PartialEq)]
pub struct DistanceAlong {
    stations: Stations,
    from: Vec3,
    /// From position 0 to position 1.
    run: Vec3,
    /// `run / |run|^2`: the position of `x` is `gradient . (x - from)`.
    gradient: Vec3,
}

impl DistanceAlong {
    /// `stations` with position 0 at `from` and 1 at `to`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for points that are not finite or that no line runs through.
    pub fn new(stations: Stations, from: Vec3, to: Vec3) -> Result<Self> {
        let run = to - from;
        let gradient = run * (1.0 / run.length_squared());
        let finite = |p: Vec3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
        if !(finite(from) && finite(run) && finite(gradient)) {
            return Err(SolidError::invalid_input(
                OP,
                "a distance that runs between two points that are one",
            ));
        }
        Ok(Self {
            stations,
            from,
            run,
            gradient,
        })
    }

    /// `stations` along `direction`, position 0 where `x . u` is `lo` and 1 where it is `hi`, `u`
    /// the unit vector of `direction` (as [`faces_reach_along`] gives them).
    ///
    /// # Errors
    ///
    /// Those of [`DistanceAlong::new`] and of a direction with no length.
    pub fn between(stations: Stations, direction: Vec3, [lo, hi]: [f64; 2]) -> Result<Self> {
        let unit = direction.unitize()?;
        if hi <= lo {
            return Err(SolidError::invalid_input(
                OP,
                "faces of no length along the direction",
            ));
        }
        Self::new(stations, unit * lo, unit * hi)
    }

    /// The distances and their positions.
    #[must_use]
    pub fn stations(&self) -> &Stations {
        &self.stations
    }

    /// The points of position 0 and 1.
    #[must_use]
    pub fn ends(&self) -> [Vec3; 2] {
        [self.from, self.from + self.run]
    }

    /// The position of `x`: 0 and 1 at the two points, below 0 and above 1 beyond them.
    #[must_use]
    pub fn position(&self, x: Vec3) -> f64 {
        self.gradient.dot(x - self.from)
    }

    /// The distance at `x`.
    ///
    /// # Errors
    ///
    /// Those of [`Stations::at`].
    pub fn at(&self, x: Vec3) -> Result<f64> {
        self.stations.at(self.position(x))
    }

    /// `x` moved by the distance `d` along the unit vector `normal`.
    #[must_use]
    pub fn moved(x: Vec3, normal: Vec3, d: f64) -> Vec3 {
        x + normal * d
    }

    /// `x` moved along the direction to the position `t`.
    #[must_use]
    pub fn level(&self, x: Vec3, t: f64) -> Vec3 {
        x + self.run * (t - self.position(x))
    }

    /// How far the position of `x` is from `t`.
    #[must_use]
    pub fn off(&self, x: Vec3, t: f64) -> f64 {
        (self.position(x) - t).abs()
    }

    /// The direction the distance runs along, a unit vector.
    #[must_use]
    pub fn direction(&self) -> Vec3 {
        self.run * (1.0 / self.run.length())
    }

    /// The least and the largest position of what reaches from `lo` to `hi` along
    /// [`DistanceAlong::direction`], both measured from the origin of space.
    #[must_use]
    pub fn positions(&self, [lo, hi]: [f64; 2]) -> [f64; 2] {
        let (length, start) = (self.run.length(), self.from.dot(self.direction()));
        [(lo - start) / length, (hi - start) / length]
    }

    /// A point of each plane, square to [`DistanceAlong::direction`], where the distance's
    /// polynomial changes, of those that part what reaches from `lo` to `hi` (as
    /// [`DistanceAlong::positions`] takes them) into two parts each more than `tol` long.
    /// Position 0 and 1 count, past which the distance is held.
    #[must_use]
    pub fn cuts(&self, reach: [f64; 2], tol: f64) -> Vec<Vec3> {
        let [lo, hi] = self.positions(reach);
        let slack = tol / self.run.length();
        self.stations
            .positions
            .iter()
            .filter(|&&t| t > lo + slack && t < hi - slack)
            .map(|&t| self.from + self.run * t)
            .collect()
    }

    /// The law of the stretch that holds the middle of what reaches from `lo` to `hi`: the whole
    /// of a face's law once the face is cut at its [`DistanceAlong::cuts`].
    ///
    /// # Errors
    ///
    /// Those of [`Law::new`].
    pub fn law_over(&self, reach: [f64; 2]) -> Result<Law> {
        let [lo, hi] = self.positions(reach);
        let middle = 0.5 * (lo + hi);
        if !(0.0..=1.0).contains(&middle) {
            let held = self.stations.at(middle)?;
            return Law::new(self.from, self.gradient, [held, 0.0, 0.0, 0.0]);
        }
        let ([t0, t1], coefficients) = self.stations.piece_at(middle)?;
        Law::new(
            self.from + self.run * t0,
            self.gradient * (1.0 / (t1 - t0)),
            coefficients,
        )
    }
}

/// `direction` at unit length; `None` for one that is not finite or has no length.
#[must_use]
pub fn unit_direction(direction: Vec3) -> Option<Vec3> {
    direction.unitize().ok()
}

/// How far the faces `faces` of `b` reach along `direction`, a unit vector: the least and the
/// largest `x . direction` over them, from the faces' tight boxes
/// ([`crate::query::face::p3::calculate_tight_bounding_box`]) on a copy turned so that
/// `direction` is its z axis (`b` itself where it runs along an axis already).
///
/// # Errors
///
/// `InvalidInput` for no faces or a direction with no length; those of the copy, the turn and the
/// boxes.
pub fn faces_reach_along(
    k: &mut Kernel,
    b: &Brep,
    faces: &[FaceId],
    direction: Vec3,
) -> Result<[f64; 2]> {
    let reach = |k: &Kernel, b: &mut Brep| -> Result<Extent3d> {
        let mut whole = Extent3d::new();
        for &f in faces {
            k.check_cancelled(OP)?;
            let one = crate::query::face::p3::calculate_tight_bounding_box(k, &mut *b, f)?;
            whole = whole.union(&one);
        }
        Ok(whole)
    };
    let mut copy = b.clone_standing_for_self_keeping_definitions()?;
    let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
    let along = [x, y, z]
        .iter()
        .position(|&a| direction == a || direction == a * -1.0);
    let [lo, hi] = if let Some(axis) = along {
        let e = reach(k, &mut copy)?;
        let (min, max) = match axis {
            0 => (e.min.x, e.max.x),
            1 => (e.min.y, e.max.y),
            _ => (e.min.z, e.max.z),
        };
        if direction.x + direction.y + direction.z > 0.0 {
            [min, max]
        } else {
            [-max, -min]
        }
    } else {
        // the coordinate axis farthest from the direction gives the turn's other two axes
        let size = [direction.x.abs(), direction.y.abs(), direction.z.abs()];
        let least = if size[0] <= size[1] && size[0] <= size[2] {
            x
        } else if size[1] <= size[2] {
            y
        } else {
            z
        };
        let a = least.cross(direction).unitize()?;
        let c = direction.cross(a);
        // rows: the images of x, y and z
        let turn = [
            [a.x, c.x, direction.x, 0.0],
            [a.y, c.y, direction.y, 0.0],
            [a.z, c.z, direction.z, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        crate::topology::brep::mirror::transform_matrix(k, &mut copy, &turn, true)?;
        let e = reach(k, &mut copy)?;
        [e.min.z, e.max.z]
    };
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return Err(SolidError::invalid_input(
            OP,
            "faces whose reach along the direction is not known",
        ));
    }
    Ok([lo, hi])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stations(at: &[[f64; 2]], smooth: bool) -> Stations {
        Stations::new(at, smooth).unwrap()
    }

    /// Straight between two values, held past the ends; positions that do not run from 0 to 1 are
    /// refused by their place.
    #[test]
    fn a_distance_runs_straight_between_its_stations() {
        let s = stations(&[[0.0, 2.0], [0.25, 4.0], [1.0, 1.0]], false);
        // 2 + 2 * (0.1 / 0.25), 4 - 3 * (0.35 / 0.75)
        for (t, d) in [(-1.0, 2.0), (0.0, 2.0), (0.1, 2.8), (0.25, 4.0)] {
            assert!((s.at(t).unwrap() - d).abs() < 1e-14, "{t}");
        }
        for (t, d) in [(0.6, 2.6), (1.0, 1.0), (3.0, 1.0)] {
            assert!((s.at(t).unwrap() - d).abs() < 1e-14, "{t}");
        }
        assert_eq!(s.constant(), None);
        let same = stations(&[[0.0, -3.0], [0.5, -3.0], [1.0, -3.0]], true);
        assert_eq!(same.constant(), Some(-3.0));
        let refused = |at: &[[f64; 2]]| Stations::new(at, false).unwrap_err();
        assert_eq!(refused(&[[0.0, 1.0]]), StationsRefusal::TooFew);
        assert_eq!(
            refused(&[[0.1, 1.0], [1.0, 2.0]]),
            StationsRefusal::EndMissing { index: 0 }
        );
        assert_eq!(
            refused(&[[0.0, 1.0], [0.9, 2.0]]),
            StationsRefusal::EndMissing { index: 1 }
        );
        assert_eq!(
            refused(&[[0.0, 1.0], [0.5, 2.0], [0.5, 3.0], [1.0, 2.0]]),
            StationsRefusal::NotIncreasing { index: 2 }
        );
        assert_eq!(
            refused(&[[0.0, 1.0], [1.0, f64::NAN]]),
            StationsRefusal::NotFinite { index: 1 }
        );
        assert_eq!(
            refused(&[[0.0, 1.0]; MOST_STATIONS + 1]),
            StationsRefusal::TooMany
        );
    }

    /// The smooth course meets every station with one slope on both sides and stays between the
    /// two values of each stretch: on `0, 1, 3` at `0, 1/2, 1` the slope at the middle is the
    /// harmonic mean of the secants 2 and 4 (Fritsch and Butland's over equal steps),
    /// `2 * 2 * 4 / (2 + 4) = 8/3`.
    #[test]
    fn a_smooth_course_has_one_slope_at_each_station() {
        let s = stations(&[[0.0, 0.0], [0.5, 1.0], [1.0, 3.0]], true);
        let h = 1e-6;
        let slope = |t: f64| (s.at(t + h).unwrap() - s.at(t - h).unwrap()) / (2.0 * h);
        assert!((slope(0.5 - 2.0 * h) - 8.0 / 3.0).abs() < 1e-4);
        assert!((slope(0.5 + 2.0 * h) - 8.0 / 3.0).abs() < 1e-4);
        let up_down = stations(&[[0.0, 1.0], [0.3, 5.0], [0.6, 5.0], [1.0, -2.0]], true);
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            let d = up_down.at(t).unwrap();
            let (lo, hi) = if t <= 0.3 {
                (1.0, 5.0)
            } else if t <= 0.6 {
                (5.0, 5.0)
            } else {
                (-2.0, 5.0)
            };
            assert!(d >= lo - 1e-12 && d <= hi + 1e-12, "{t}: {d}");
        }
    }

    /// The laws of the parts are the course itself, and the cuts are its stations inside the
    /// reach: along a slanted line of length 50, for a face that reaches past both ends.
    #[test]
    fn the_parts_have_the_course_of_the_whole() {
        let from = Vec3::new(1.0, 2.0, 3.0);
        let to = Vec3::new(31.0, 2.0, 43.0);
        for smooth in [false, true] {
            let s = stations(&[[0.0, 1.0], [0.4, 3.0], [1.0, -1.0]], smooth);
            let along = DistanceAlong::new(s, from, to).unwrap();
            let dir = Vec3::new(0.6, 0.0, 0.8);
            assert!((along.direction() - dir).length() < 1e-15);
            // from . dir = 3
            let cuts = along.cuts([-7.0, 63.0], 1e-6);
            assert_eq!(cuts.len(), 3);
            for (cut, t) in cuts.iter().zip([0.0, 0.4, 1.0]) {
                assert!((*cut - (from + dir * (50.0 * t))).length() < 1e-12);
            }
            assert!(along.cuts([3.0, 23.0], 1e-6).is_empty());
            let side = Vec3::new(0.8, 5.0, -0.6);
            for reach in [[-7.0, 3.0], [3.0, 23.0], [23.0, 53.0], [53.0, 63.0]] {
                let law = along.law_over(reach).unwrap();
                for i in 0..=50 {
                    let h = reach[0] + (reach[1] - reach[0]) * f64::from(i) / 50.0;
                    let x = dir * h + side;
                    let asked = along.at(x).unwrap();
                    assert!((law.at(x) - asked).abs() < 1e-12, "{smooth} {h}");
                }
            }
        }
        let one = stations(&[[0.0, 1.0], [1.0, 2.0]], false);
        assert!(DistanceAlong::new(one, from, from).is_err());
    }
}
